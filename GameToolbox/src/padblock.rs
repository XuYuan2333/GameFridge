//! 面板打开期间的手柄独占：
//! 1) 主进程创建共享内存 `Local\GameToolboxPadBlock`，记录 active 与心跳（由输入线程每 60–100ms 刷新）；
//! 2) 打开面板时把内嵌的 `gtpadblock_x64/x86.dll` 注入当前游戏进程（异步，不阻塞 UI 线程）；
//! 3) DLL 用 MinHook 钩住 XInput 的读取接口，在 active 且心跳新鲜时把按键/扳机/摇杆清零并吞掉
//!    keystroke 队列，让游戏认为手柄仍连接但没有任何输入；面板收起（active=0）立即恢复透传。
//! 只注入普通游戏进程：跳过系统外壳/浏览器/启动器，检测到反作弊的进程直接跳过以免封号。
use crate::fridge;
use crate::limiter::inject;
use crate::native;
use crate::store;
use egui::Context;
use std::path::PathBuf;
use std::sync::{mpsc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const DLL64: &[u8] = include_bytes!("../resources/gtpadblock_x64.dll");
const DLL86: &[u8] = include_bytes!("../resources/gtpadblock_x86.dll");

const MAP_NAME: &str = "Local\\GameToolboxPadBlock";
const MAGIC: i32 = 0x4750_4231; // 'GPB1'
const SIZE: usize = 4096;
const OFF_MAGIC: usize = 0;
const OFF_ACTIVE: usize = 4;
const OFF_OWNER_PID: usize = 8;
const OFF_HEARTBEAT: usize = 12;

struct Shared {
    ptr: *mut u8,
}

// 共享内存指针只调用 Win32 读写；跨线程只做 4 字节 volatile 访问。
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

static SHM: OnceLock<Shared> = OnceLock::new();

#[inline]
unsafe fn rd(ptr: *mut u8, off: usize) -> i32 {
    std::ptr::read_volatile(ptr.add(off) as *const i32)
}

#[inline]
unsafe fn wr(ptr: *mut u8, off: usize, v: i32) {
    std::ptr::write_volatile(ptr.add(off) as *mut i32, v);
}

/// 创建共享内存并复位为「未激活」。在 App::new 中调用一次。
pub fn init() {
    if SHM.get().is_some() {
        return;
    }
    unsafe {
        let h = native::create_file_mapping(MAP_NAME, SIZE as u32);
        if h.is_null() {
            return;
        }
        let p = native::MapViewOfFile(h, 0x0006 /* READ|WRITE */, 0, 0, SIZE) as *mut u8;
        if p.is_null() {
            native::CloseHandle(h);
            return;
        }
        // 映射句柄故意不关：保证命名共享内存对象活到进程结束。
        wr(p, OFF_MAGIC, MAGIC);
        wr(p, OFF_ACTIVE, 0);
        wr(p, OFF_OWNER_PID, native::GetCurrentProcessId() as i32);
        wr(p, OFF_HEARTBEAT, native::GetTickCount() as i32);
        let _ = SHM.set(Shared { ptr: p });
    }
}

/// 面板开始显示（含滑入动画）时置 1，收起完成时置 0；同时刷新心跳。
pub fn set_active(on: bool) {
    if let Some(s) = SHM.get() {
        unsafe {
            wr(s.ptr, OFF_ACTIVE, if on { 1 } else { 0 });
            if on {
                wr(s.ptr, OFF_HEARTBEAT, native::GetTickCount() as i32);
            }
        }
    }
}

/// 输入线程每次轮询调用：只在激活时刷新心跳，保证 DLL 侧不会因 900ms 超时提前放行。
pub fn heartbeat_if_active() {
    if let Some(s) = SHM.get() {
        unsafe {
            if rd(s.ptr, OFF_ACTIVE) != 0 {
                wr(s.ptr, OFF_HEARTBEAT, native::GetTickCount() as i32);
            }
        }
    }
}

pub fn is_active() -> bool {
    SHM.get()
        .map(|s| unsafe { rd(s.ptr, OFF_ACTIVE) != 0 })
        .unwrap_or(false)
}

pub fn pid_of_window(hwnd: isize) -> u32 {
    if hwnd == 0 {
        return 0;
    }
    let mut pid = 0u32;
    unsafe {
        native::GetWindowThreadProcessId(hwnd as native::HWND, &mut pid);
    }
    pid
}

// ------------------------------------------------------------ 后台注入

struct Job {
    pid: u32,
    ctx: Context,
}

static JOB_TX: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
static NOTICES: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

fn push_notice(ctx: &Context, msg: &str) {
    if let Ok(mut q) = NOTICES.get_or_init(|| Mutex::new(Vec::new())).lock() {
        if q.last().map(|s| s == msg).unwrap_or(false) {
            return;
        }
        q.push(msg.to_string());
    }
    ctx.request_repaint();
}

/// 取出后台注入线程产生的提示（由 UI 线程在 poll_async 中消费）。
pub fn take_notices() -> Vec<String> {
    NOTICES
        .get()
        .and_then(|m| m.lock().ok())
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

/// 请求把一个游戏进程纳入手柄独占（后台线程执行，可能已经注入过则自动跳过）。
pub fn request_inject(pid: u32, ctx: Context) {
    if pid == 0 || pid == unsafe { native::GetCurrentProcessId() } {
        return;
    }
    let tx = JOB_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        thread::spawn(move || worker(rx));
        tx
    });
    let _ = tx.send(Job { pid, ctx });
}

pub fn skip_process_name(name: &str) -> bool {
    const SKIP: &[&str] = &[
        "explorer.exe",
        "dwm.exe",
        "sihost.exe",
        "ctfmon.exe",
        "fontdrvhost.exe",
        "taskhostw.exe",
        "runtimebroker.exe",
        "svchost.exe",
        "shellexperiencehost.exe",
        "startmenuexperiencehost.exe",
        "searchhost.exe",
        "searchapp.exe",
        "textinputhost.exe",
        "applicationframehost.exe",
        "lockapp.exe",
        "widgets.exe",
        "widgetservice.exe",
        "systemsettings.exe",
        "taskmgr.exe",
        "windowsterminal.exe",
        "openconsole.exe",
        "cmd.exe",
        "powershell.exe",
        "pwsh.exe",
        "notepad.exe",
        "code.exe",
        "devenv.exe",
        "chrome.exe",
        "msedge.exe",
        "firefox.exe",
        "opera.exe",
        "brave.exe",
        "vivaldi.exe",
        "steam.exe",
        "steamwebhelper.exe",
        "epicgameslauncher.exe",
        "eadesktop.exe",
        "upc.exe",
        "ubisoftconnect.exe",
        "battlenet.exe",
        "qq.exe",
        "wechat.exe",
        "weixin.exe",
        "feishu.exe",
        "lark.exe",
        "dingtalk.exe",
        "discord.exe",
        "telegram.exe",
        "xboxapp.exe",
        "xboxpcapp.exe",
        "xboxpcappft.exe",
        "xboxgamebar.exe",
        "xboxgamebarwidgets.exe",
        "xboxgameoverlay.exe",
        "gamebar.exe",
        "gamebarftserver.exe",
        "gamebarpresencewriter.exe",
        "gamingservices.exe",
        "gamingservicesui.exe",
        "shellhost.exe",
        "gametoolbox.exe",
        "gamefridge.exe",
        "halodeck.exe",
    ];
    let lower = name.to_lowercase();
    if SKIP.contains(&lower.as_str()) {
        return true;
    }
    // 华硕奥创 / 控制中心：不要注入官方外壳进程
    lower.contains("armourycrate") || lower.contains("armoury crate") || lower == "acse.exe"
}

fn ensure_dll(x86: bool) -> Option<String> {
    let data = if x86 { DLL86 } else { DLL64 };
    let dir = store::bin_dir();
    let file: PathBuf = dir.join(if x86 { "gtpadblock_x86.dll" } else { "gtpadblock_x64.dll" });
    let need = match std::fs::read(&file) {
        Ok(old) => old != data,
        Err(_) => true,
    };
    if need {
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(&file, data).ok()?;
    }
    Some(file.to_string_lossy().to_string())
}

// ------------------------------------------------------------ 反作弊判定（只看是否真正在运行）
// 旧逻辑只要游戏目录里有两个层级内的反作弊特征文件名就跳过；单机游戏目录里残留的
// EasyAntiCheat / start_protected_game 等安装文件会被误判成反作弊，导致手柄独占不生效。
// 现在只在这几种情况下认为反作弊处于激活状态：
//   1) 目标进程里已加载反作弊模块（BEClient / SGuard / ACE / EasyAntiCheat 等）；
//   2) 目标进程的父进程链是反作弊启动器 / 反作弊进程；
//   3) 目录里有对应特征文件，并且同族反作弊进程确实在运行。
const AC_NAME_HINTS: &[&str] = &[
    "easyanticheat",
    "startprotectedgame",
    "beservice",
    "battleye",
    "belauncher",
    "sguard",
    "aceguard",
    "acebase",
    "acessc",
    "anticheatexpert",
    "eaanticheat",
    "eaaanticheat",
    "eaaaticheat",
    "denuvoanticheat",
    "gamemon",
    "nprotect",
    "gameguard",
    "xigncode",
    "wellbia",
    "randgrid",
];
const AC_MODULE_HINTS: &[&str] = &[
    "easyanticheat",
    "beclient",
    "battleye",
    "beservice",
    "sguard",
    "aceguard",
    "acebase",
    "acessc",
    "anticheatexpert",
    "eaanticheat",
    "eaaanticheat",
    "eaaaticheat",
    "denuvoanticheat",
    "gamemon",
    "nprotect",
    "gameguard",
    "xigncode",
    "wellbia",
    "randgrid",
];

fn squash(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// 去掉目录与 .exe 后缀后规整为纯小写字母数字，便于匹配带空格 / 下划线的进程名。
fn squash_stem(raw: &str) -> String {
    let base = raw.rsplit(['\\', '/']).next().unwrap_or(raw);
    let stem = if base.to_ascii_lowercase().ends_with(".exe") {
        &base[..base.len() - 4]
    } else {
        base
    };
    squash(stem)
}

fn is_ac_process_name(raw: &str, extra: Option<&[&str]>) -> bool {
    let n = squash_stem(raw);
    if n == "vgc" || n == "vgtray" {
        return true;
    }
    let hit = AC_NAME_HINTS.iter().any(|h| n.contains(h));
    if hit {
        return true;
    }
    extra
        .map(|hints| hints.iter().any(|h| n.contains(h)))
        .unwrap_or(false)
}

fn process_table() -> Vec<(u32, u32, String)> {
    let mut out = Vec::new();
    unsafe {
        let snap = native::CreateToolhelp32Snapshot(native::TH32CS_SNAPPROCESS, 0);
        if snap == native::INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e = native::PROCESSENTRY32W::default();
        if native::Process32FirstW(snap, &mut e) != 0 {
            loop {
                out.push((
                    e.th32_process_id,
                    e.th32_parent_process_id,
                    native::from_wide(&e.sz_exe_file),
                ));
                if native::Process32NextW(snap, &mut e) == 0 {
                    break;
                }
            }
        }
        native::CloseHandle(snap);
    }
    out
}

fn target_has_ac_module(pid: u32) -> Option<String> {
    unsafe {
        let mut snap = native::CreateToolhelp32Snapshot(
            native::TH32CS_SNAPMODULE | native::TH32CS_SNAPMODULE32,
            pid,
        );
        if snap == native::INVALID_HANDLE_VALUE {
            snap = native::CreateToolhelp32Snapshot(native::TH32CS_SNAPMODULE, pid);
            if snap == native::INVALID_HANDLE_VALUE {
                return None;
            }
        }
        let mut e = native::MODULEENTRY32W::default();
        let mut hit = None;
        if native::Module32FirstW(snap, &mut e) != 0 {
            loop {
                let name = native::from_wide(&e.sz_module);
                let n = squash(&name);
                if AC_MODULE_HINTS.iter().any(|h| n.contains(*h)) {
                    hit = Some(name);
                    break;
                }
                if native::Module32NextW(snap, &mut e) == 0 {
                    break;
                }
            }
        }
        native::CloseHandle(snap);
        hit
    }
}

fn parent_is_ac(procs: &[(u32, u32, String)], pid: u32) -> Option<String> {
    let mut cur = pid;
    for _ in 0..4 {
        let Some((_, ppid, _)) = procs.iter().find(|(p, _, _)| *p == cur) else {
            break;
        };
        if *ppid == 0 || *ppid == cur {
            break;
        }
        let Some((_, _, name)) = procs.iter().find(|(p, _, _)| p == ppid) else {
            break;
        };
        if is_ac_process_name(name, None) {
            return Some(name.clone());
        }
        cur = *ppid;
    }
    None
}

/// 把目录里命中的反作弊文件名归到同族进程特征；未知返回 None。
fn ac_family_hints(hit: &str) -> Option<&'static [&'static str]> {
    let h = squash(hit);
    if h.contains("easyanticheat") || h.contains("startprotectedgame") {
        Some(&["easyanticheat", "startprotectedgame"])
    } else if h.contains("battleye") || h.contains("beservice") {
        Some(&["battleye", "beservice", "belauncher"])
    } else if h.contains("sguard")
        || h.contains("aceguard")
        || h.contains("acebase")
        || h.contains("acessc")
        || h.contains("anticheatexpert")
    {
        Some(&[
            "sguard",
            "aceguard",
            "acebase",
            "acessc",
            "anticheatexpert",
        ])
    } else if h.contains("vgk") || h.contains("vgc") {
        Some(&["vgc", "vgtray"])
    } else if h.contains("eaanticheat") || h.contains("eaaanticheat") || h.contains("eaaaticheat") {
        Some(&["eaanticheat", "eaaanticheat", "eaaaticheat"])
    } else if h.contains("denuvoanticheat") {
        Some(&["denuvoanticheat"])
    } else if h.contains("nprotect") || h.contains("gameguard") || h.contains("gamemon") {
        Some(&["nprotect", "gameguard", "gamemon"])
    } else if h.contains("xigncode") || h.contains("wellbia") {
        Some(&["xigncode", "wellbia"])
    } else if h.contains("randgrid") {
        Some(&["randgrid"])
    } else {
        None
    }
}

fn active_ac_name(
    procs: &[(u32, u32, String)],
    hit: &str,
) -> Option<String> {
    if let Some(hints) = ac_family_hints(hit) {
        let mut matched = None;
        for (_, _, name) in procs {
            if is_ac_process_name(name, Some(hints)) {
                matched = Some(name.clone());
                break;
            }
        }
        return matched;
    }
    // 未归类的特征：有同族进程名就直接报，否则保守视为激活（保持旧行为）。
    procs
        .iter()
        .find(|(_, _, name)| is_ac_process_name(name, None))
        .map(|(_, _, name)| name.clone())
        .or_else(|| Some(hit.to_string()))
}

fn detect_active_anti_cheat(pid: u32, procs: &[(u32, u32, String)]) -> Option<String> {
    if let Some(m) = target_has_ac_module(pid) {
        return Some(m);
    }
    if let Some(p) = parent_is_ac(procs, pid) {
        return Some(p);
    }
    if let Some(hit) = fridge::detect_anti_cheat(pid) {
        return active_ac_name(procs, &hit);
    }
    None
}

fn retain_recent(v: &mut Vec<(u32, Instant)>, pid: u32) {
    v.retain(|(p, _)| *p != pid);
    if v.len() > 64 {
        let drop_n = v.len() - 64;
        v.drain(0..drop_n);
    }
}

fn worker(rx: mpsc::Receiver<Job>) {
    // 已成功注入 / 已决定跳过（反作弊、非游戏）/ 已提示权限错误的 pid，避免每次打开面板重复处理。
    let mut injected: Vec<u32> = Vec::new();
    let mut skipped: Vec<u32> = Vec::new();
    let mut warned: Vec<u32> = Vec::new();
    let mut failed: Vec<(u32, Instant)> = Vec::new();

    while let Ok(job) = rx.recv() {
        let pid = job.pid;
        if injected.contains(&pid) {
            // 进程已退出 / 模块被卸载（PID 复用）时重新注入，否则跳过
            if inject::get_module_base(pid, "gtpadblock_x64.dll") != 0
                || inject::get_module_base(pid, "gtpadblock_x86.dll") != 0
            {
                continue;
            }
            injected.retain(|p| *p != pid);
        }
        if skipped.contains(&pid) {
            continue;
        }
        if let Some((_, t)) = failed.iter().find(|(p, _)| *p == pid) {
            if t.elapsed() < Duration::from_secs(4) {
                continue;
            }
        }
        let Some(name) = native::process_name(pid) else {
            // 进程已退出
            skipped.push(pid);
            continue;
        };
        if skip_process_name(&name) {
            skipped.push(pid);
            continue;
        }
        // 只在反作弊确实处于激活状态时跳过注入；单机游戏目录里残留的安装文件不算。
        let procs = process_table();
        if let Some(ac) = detect_active_anti_cheat(pid, &procs) {
            skipped.push(pid);
            if !warned.contains(&pid) {
                warned.push(pid);
                push_notice(
                    &job.ctx,
                    &format!("检测到运行中的反作弊（{}），已跳过手柄独占以免封号", ac),
                );
            }
            continue;
        }
        let (Some(dll64), Some(dll86)) = (ensure_dll(false), ensure_dll(true)) else {
            if !warned.contains(&pid) {
                warned.push(pid);
                push_notice(&job.ctx, "手柄独占模块释放失败（可能被杀毒软件拦截）");
            }
            continue;
        };
        match inject::inject_dll(pid, &dll64, &dll86) {
            Ok(()) => {
                injected.push(pid);
                retain_recent(&mut failed, pid);
                if injected.len() > 64 {
                    injected.remove(0);
                }
            }
            Err(e) => {
                retain_recent(&mut failed, pid);
                failed.push((pid, Instant::now()));
                // 只在权限不足时提示一次；受保护进程/反作弊等安静跳过，不打扰游戏。
                if (e.contains("拒绝访问") || e.contains("管理员")) && !warned.contains(&pid) {
                    warned.push(pid);
                    push_notice(
                        &job.ctx,
                        "手柄独占未生效：游戏以管理员身份运行时，请同样以管理员身份运行工具箱",
                    );
                }
            }
        }
    }
}