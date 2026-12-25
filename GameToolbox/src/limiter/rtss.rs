//! RTSS（RivaTuner Statistics Server）后端。
//!
//! 社区项目（Handheld Companion 等）的调用方式本身不复杂：
//!   LoadProfile("") -> SetProfileProperty("FramerateLimit", fps) -> SaveProfile("") -> UpdateProfiles()
//! 但实测/逆向确认有三个关键点：
//!   1. RTSS 7.3.x 的 RTSS.exe 带 requireAdministrator 清单，必须以管理员身份运行；
//!   2. RTSSHooks64.dll 的 SaveProfile 是向 RTSS 窗口发 WM_COPYDATA，RTSS 未运行或调用方完整性级别更低时
//!      会静默失效（接口仍返回 TRUE）；必须由管理员进程调用，并确认 Profiles\Global 实际写入成功；
//!   3. RTSS 必须在游戏启动前运行，否则挂接不到已在运行的游戏。
//!
//! 因此工具箱主进程保持普通权限、常驻托盘，仅在启用 RTSS 时用 `--rtss-helper` 拉起一个同 exe 的
//! 管理员辅助进程（UAC 一次）：由它启动/保活 RTSS、写入全局帧率上限并校验磁盘结果，退出时恢复原值。
//! 普通权限的主进程通过共享内存 `Local\GameToolboxRtss` 与辅助进程通信。
use crate::native;
use std::ffi::{c_char, c_void, CString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

pub const HELPER_ARG: &str = "--rtss-helper";

const MAP_NAME: &str = "Local\\GameToolboxRtss";
const MAGIC: i32 = 0x5352_5447; // 'G','T','R','S' (little-endian bytes 47 54 52 53)
const SHM_SIZE: usize = 4096;

const OFF_MAGIC: usize = 0;
const OFF_MAIN_PID: usize = 4;
const OFF_HELPER_PID: usize = 8;
const OFF_HELPER_HB: usize = 12;
const OFF_REQ_SEQ: usize = 16;
const OFF_REQ_FPS: usize = 20;
const OFF_ACK_SEQ: usize = 24;
const OFF_STATUS: usize = 28;
const OFF_ACK_OK: usize = 32;
const OFF_ACTUAL_FPS: usize = 36;
const OFF_RTSS_PID: usize = 40;
const OFF_MSG: usize = 64;
const MSG_LEN: usize = 360;
const OFF_RUNTIME_ERR: usize = 432;

const STATUS_INIT: i32 = 0;
const STATUS_READY: i32 = 1;
const STATUS_APPLYING: i32 = 2;
const STATUS_FAILED: i32 = 3;

type LoadProfileFn = unsafe extern "system" fn(*const c_char);
type GetPropFn = unsafe extern "system" fn(*const c_char, *mut c_void, u32) -> i32;
type SetPropFn = unsafe extern "system" fn(*const c_char, *mut c_void, u32) -> i32;
type UpdateProfilesFn = unsafe extern "system" fn();

#[derive(Clone, Copy)]
struct Api {
    load_profile: LoadProfileFn,
    save_profile: LoadProfileFn,
    get_prop: GetPropFn,
    set_prop: SetPropFn,
    update_profiles: UpdateProfilesFn,
}

// ------------------------------------------------------------ RTSS 安装信息

fn install_dir() -> Option<PathBuf> {
    let mut candidates: Vec<String> = Vec::new();
    for key in [
        "SOFTWARE\\WOW6432Node\\Unwinder\\RTSS",
        "SOFTWARE\\Unwinder\\RTSS",
    ] {
        if let Some(s) = native::reg_read_hklm(key, "InstallDir") {
            candidates.push(s);
        }
    }
    if let Some(pf86) = std::env::var_os("ProgramFiles(x86)") {
        candidates.push(
            PathBuf::from(pf86)
                .join("RivaTuner Statistics Server")
                .to_string_lossy()
                .to_string(),
        );
    }
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        candidates.push(
            PathBuf::from(pf)
                .join("RivaTuner Statistics Server")
                .to_string_lossy()
                .to_string(),
        );
    }
    for dir in candidates {
        let d = PathBuf::from(&dir);
        if d.join("RTSS.exe").is_file() && d.join("RTSSHooks64.dll").is_file() {
            return Some(d);
        }
    }
    None
}

pub fn installed() -> bool {
    install_dir().is_some()
}

/// 运行中的 RTSS 进程 PID。
pub fn running() -> Option<u32> {
    native::find_process_by_exe("RTSS.exe")
}

fn rtss_window_ready() -> bool {
    let class = native::wide("RTSS");
    let title = native::wide("RivaTuner Statistics Server");
    unsafe {
        !native::FindWindowW(class.as_ptr(), std::ptr::null()).is_null()
            || !native::FindWindowW(std::ptr::null(), title.as_ptr()).is_null()
    }
}

fn load_api(dir: &Path) -> Option<Api> {
    unsafe {
        let dir_s = dir.to_string_lossy();
        native::set_dll_directory(&dir_s);
        let dll = dir.join("RTSSHooks64.dll");
        let h = native::LoadLibraryW(native::wide(&dll.to_string_lossy()).as_ptr());
        if h.is_null() {
            return None;
        }
        let get = |name: &str| -> Option<*mut c_void> {
            let p = native::GetProcAddress(h, native::wide_bytes_pub(name).as_ptr());
            if p.is_null() { None } else { Some(p) }
        };
        let load_profile = get("LoadProfile")?;
        let save_profile = get("SaveProfile")?;
        let get_prop = get("GetProfileProperty")?;
        let set_prop = get("SetProfileProperty")?;
        let update_profiles = get("UpdateProfiles")?;
        Some(Api {
            load_profile: std::mem::transmute::<*mut c_void, LoadProfileFn>(load_profile),
            save_profile: std::mem::transmute::<*mut c_void, LoadProfileFn>(save_profile),
            get_prop: std::mem::transmute::<*mut c_void, GetPropFn>(get_prop),
            set_prop: std::mem::transmute::<*mut c_void, SetPropFn>(set_prop),
            update_profiles: std::mem::transmute::<*mut c_void, UpdateProfilesFn>(update_profiles),
        })
    }
}

fn read_global_limit_from_disk(dir: &Path) -> Option<i32> {
    let bytes = fs::read(dir.join("Profiles").join("Global")).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut in_framerate = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') && l.ends_with(']') {
            in_framerate = l.eq_ignore_ascii_case("[Framerate]");
            continue;
        }
        if in_framerate {
            if let Some((k, v)) = l.split_once('=') {
                if k.trim().eq_ignore_ascii_case("Limit") {
                    if let Ok(n) = v.trim().parse::<i32>() {
                        return Some(n.max(0));
                    }
                }
            }
        }
    }
    None
}

// ------------------------------------------------------------ 主进程侧共享内存

struct Shm {
    mapping: native::HANDLE,
    ptr: *mut u8,
}

unsafe impl Send for Shm {}
unsafe impl Sync for Shm {}

impl Shm {
    fn create_or_open() -> Option<Self> {
        let h = native::create_file_mapping(MAP_NAME, SHM_SIZE as u32);
        if h.is_null() {
            return None;
        }
        Self::map(h)
    }

    fn open_existing() -> Option<Self> {
        let h = native::open_file_mapping(MAP_NAME, 0x0006); // FILE_MAP_READ | FILE_MAP_WRITE
        if h.is_null() {
            return None;
        }
        Self::map(h)
    }

    fn map(h: native::HANDLE) -> Option<Self> {
        unsafe {
            let p = native::MapViewOfFile(h, 0x0006, 0, 0, SHM_SIZE) as *mut u8;
            if p.is_null() {
                native::CloseHandle(h);
                return None;
            }
            Some(Self { mapping: h, ptr: p })
        }
    }

    fn read_i32(&self, off: usize) -> i32 {
        if self.ptr.is_null() {
            return 0;
        }
        unsafe { std::ptr::read_volatile(self.ptr.add(off) as *const i32) }
    }

    fn write_i32(&self, off: usize, value: i32) {
        if !self.ptr.is_null() {
            unsafe { std::ptr::write_volatile(self.ptr.add(off) as *mut i32, value) }
        }
    }

    fn write_str(&self, off: usize, max: usize, text: &str) {
        if self.ptr.is_null() || max == 0 {
            return;
        }
        let mut bytes = text.as_bytes();
        if bytes.len() >= max {
            bytes = &bytes[..max - 1];
        }
        unsafe {
            let dst = self.ptr.add(off);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
            std::ptr::write_volatile(dst.add(bytes.len()), 0);
        }
    }

    fn read_str(&self, off: usize, max: usize) -> String {
        if self.ptr.is_null() {
            return String::new();
        }
        let mut v = Vec::new();
        for i in 0..max {
            let b = unsafe { std::ptr::read_volatile(self.ptr.add(off + i)) };
            if b == 0 {
                break;
            }
            v.push(b);
        }
        String::from_utf8_lossy(&v).to_string()
    }

    fn init_client(&self) {
        let pid = unsafe { native::GetCurrentProcessId() } as i32;
        self.write_i32(OFF_MAIN_PID, pid);
        self.write_i32(OFF_HELPER_PID, 0);
        self.write_i32(OFF_HELPER_HB, 0);
        self.write_i32(OFF_REQ_SEQ, 0);
        self.write_i32(OFF_REQ_FPS, -1);
        self.write_i32(OFF_ACK_SEQ, 0);
        self.write_i32(OFF_STATUS, STATUS_INIT);
        self.write_i32(OFF_ACK_OK, 1);
        self.write_i32(OFF_ACTUAL_FPS, -1);
        self.write_i32(OFF_RTSS_PID, 0);
        self.write_str(OFF_MSG, MSG_LEN, "");
        self.write_str(OFF_RUNTIME_ERR, MSG_LEN, "");
        self.write_i32(OFF_MAGIC, MAGIC);
    }
}

impl Drop for Shm {
    fn drop(&mut self) {
        unsafe {
            if !self.ptr.is_null() {
                native::UnmapViewOfFile(self.ptr as *const c_void);
            }
            if !self.mapping.is_null() {
                native::CloseHandle(self.mapping);
            }
        }
    }
}

static SHM: OnceLock<Option<Shm>> = OnceLock::new();
static SEQ: AtomicI32 = AtomicI32::new(0);
static SPAWN_LOCK: Mutex<()> = Mutex::new(());
static NOTICES: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());

fn client_shm() -> Option<&'static Shm> {
    SHM.get_or_init(|| {
        let shm = Shm::create_or_open()?;
        shm.init_client();
        Some(shm)
    })
    .as_ref()
}

fn helper_alive(shm: &Shm) -> bool {
    let pid = shm.read_i32(OFF_HELPER_PID);
    if pid <= 0 {
        return false;
    }
    let hb = shm.read_i32(OFF_HELPER_HB) as u32;
    let now = unsafe { native::GetTickCount() };
    now.wrapping_sub(hb) < 1500
}

fn push_notice(text: impl Into<String>, error: bool) {
    if let Ok(mut list) = NOTICES.lock() {
        list.push((text.into(), error));
    }
}

/// 取出 RTSS 后台线程产生的提示（由限帧服务 tick 消费为 toast）。
pub fn take_notices() -> Vec<(String, bool)> {
    NOTICES
        .lock()
        .map(|mut v| std::mem::take(&mut *v))
        .unwrap_or_default()
}

// ------------------------------------------------------------ 主进程调用接口

fn wait_helper_ready(shm: &Shm, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    loop {
        let status = shm.read_i32(OFF_STATUS);
        if status == STATUS_FAILED {
            let m = shm.read_str(OFF_MSG, MSG_LEN);
            return Err(if m.is_empty() {
                "RTSS 辅助进程初始化失败。".into()
            } else {
                m
            });
        }
        if status == STATUS_READY && helper_alive(shm) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            let m = shm.read_str(OFF_MSG, MSG_LEN);
            return Err(if m.is_empty() {
                "RTSS 启动超时：请确认 RTSS 能正常打开，然后重试。".into()
            } else {
                m
            });
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn ensure_helper() -> Result<(), String> {
    let _guard = SPAWN_LOCK
        .lock()
        .map_err(|_| "RTSS 启动锁异常。".to_string())?;
    if !installed() {
        return Err("未检测到 RTSS（RivaTuner Statistics Server），请先安装，或把引擎切换为「内置引擎」。".into());
    }
    let shm = client_shm().ok_or_else(|| "无法创建 RTSS 通信共享内存。".to_string())?;
    if helper_alive(shm) && shm.read_i32(OFF_STATUS) != STATUS_FAILED {
        return wait_helper_ready(shm, Duration::from_secs(25));
    }
    // 重置握手字段，准备启动新的辅助进程
    shm.write_i32(OFF_HELPER_PID, 0);
    shm.write_i32(OFF_HELPER_HB, 0);
    shm.write_i32(OFF_ACK_SEQ, shm.read_i32(OFF_REQ_SEQ));
    shm.write_i32(OFF_ACK_OK, 1);
    shm.write_i32(OFF_STATUS, STATUS_INIT);
    shm.write_i32(OFF_ACTUAL_FPS, -1);
    shm.write_i32(OFF_RTSS_PID, 0);
    shm.write_str(OFF_MSG, MSG_LEN, "");
    shm.write_str(OFF_RUNTIME_ERR, MSG_LEN, "");
    let exe = std::env::current_exe()
        .map_err(|e| format!("无法获取工具箱路径：{}", e))?
        .to_string_lossy()
        .to_string();
    if !native::shell_execute_runas(&exe, HELPER_ARG) {
        return Err("需要管理员授权才能启动并控制 RTSS（RTSS 本身必须以管理员运行）。\n请重新操作，并在 Windows 弹窗中点「是」；若没有弹窗，请右键工具箱「以管理员身份运行」。".into());
    }
    wait_helper_ready(shm, Duration::from_secs(25))
}

fn request_limit(shm: &Shm, fps: i32, timeout: Duration) -> Result<(), String> {
    let fps = fps.clamp(0, 240);
    let seq = SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    shm.write_str(OFF_MSG, MSG_LEN, "");
    shm.write_i32(OFF_ACK_OK, 0);
    shm.write_i32(OFF_REQ_FPS, fps);
    shm.write_i32(OFF_REQ_SEQ, seq);
    let deadline = Instant::now() + timeout;
    loop {
        if shm.read_i32(OFF_ACK_SEQ) == seq {
            if shm.read_i32(OFF_ACK_OK) == 1 {
                return Ok(());
            }
            let m = shm.read_str(OFF_MSG, MSG_LEN);
            return Err(if m.is_empty() {
                format!("RTSS 应用 {} FPS 失败。", fps)
            } else {
                m
            });
        }
        if !helper_alive(shm) {
            return Err("RTSS 辅助进程意外退出。".into());
        }
        if Instant::now() >= deadline {
            return Err("RTSS 没有及时响应，请重试。".into());
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// 后台预启动 RTSS（用于「先选 RTSS 引擎 / 启动时恢复 RTSS 锁帧」场景）。
/// `announce=true` 时会把成功/失败结果推到限帧服务的 toast 队列；启动时预启动传 false（不推 toast，但首次仍会弹一次 UAC）。
pub fn prewarm_async(announce: bool) {
    if !installed() {
        if announce {
            push_notice("未检测到 RTSS：请先安装 RTSS，或继续使用内置引擎。", true);
        }
        return;
    }
    thread::spawn(move || match ensure_helper() {
        Ok(()) => {
            if announce {
                push_notice("RTSS 已启动，可锁定 Vulkan / OpenGL 游戏", false);
            }
        }
        Err(e) => {
            if announce {
                push_notice(format!("RTSS 启动失败：{}", e), true);
            }
        }
    });
}

/// 由后台工作线程调用：必要时请求管理员权限拉起辅助进程并启动 RTSS，再写入目标帧率。
pub fn apply_start(fps: i32) -> Result<(), String> {
    ensure_helper()?;
    let shm = client_shm().ok_or_else(|| "无法创建 RTSS 通信共享内存。".to_string())?;
    request_limit(shm, fps, Duration::from_secs(20))
}

/// 不触发 UAC 的配置请求：辅助进程已存在时改帧率 / 停止时恢复原值。
pub fn apply(fps: i32) -> Result<(), String> {
    let Some(shm) = client_shm() else {
        return if fps == 0 {
            Ok(())
        } else {
            Err("无法创建 RTSS 通信共享内存。".into())
        };
    };
    if !helper_alive(shm) {
        return if fps == 0 {
            Ok(())
        } else {
            Err("RTSS 辅助进程未运行，请重新开启锁帧（会请求一次管理员授权）。".into())
        };
    }
    let status = shm.read_i32(OFF_STATUS);
    if status == STATUS_FAILED {
        let m = shm.read_str(OFF_MSG, MSG_LEN);
        return Err(if m.is_empty() {
            "RTSS 辅助进程启动失败。".into()
        } else {
            m
        });
    }
    if status != STATUS_READY {
        return if fps == 0 {
            Ok(())
        } else {
            Err("RTSS 正在启动，请稍候再试。".into())
        };
    }
    request_limit(shm, fps, Duration::from_millis(2500))
}

/// 限帧看门狗：确认辅助进程还在、RTSS 没有报运行时错误。辅助进程自己会保活 RTSS 并补回被重置的帧率。
pub fn check_active() -> Result<(), String> {
    let Some(shm) = client_shm() else {
        return Err("RTSS 通信共享内存不可用，锁帧已停止。".into());
    };
    if !helper_alive(shm) {
        return Err("RTSS 辅助进程已退出，锁帧已停止，请重新开启锁帧。".into());
    }
    let status = shm.read_i32(OFF_STATUS);
    if status == STATUS_FAILED {
        let m = shm.read_str(OFF_MSG, MSG_LEN);
        return Err(if m.is_empty() {
            "RTSS 锁帧失败，已停止。".into()
        } else {
            m
        });
    }
    let err = shm.read_str(OFF_RUNTIME_ERR, MSG_LEN);
    if !err.is_empty() {
        return Err(format!("RTSS 锁帧中断：{}", err));
    }
    Ok(())
}

// ------------------------------------------------------------ 管理员辅助进程

fn touch_helper_hb(shm: &Shm) {
    shm.write_i32(OFF_HELPER_HB, unsafe { native::GetTickCount() } as i32);
}

fn ensure_rtss_running(shm: &Shm, dir: &Path) -> Result<(), String> {
    if running().is_none() {
        let exe = dir.join("RTSS.exe");
        if !native::shell_execute_minimized(&exe.to_string_lossy(), &dir.to_string_lossy()) {
            return Err("启动 RTSS.exe 失败（辅助进程已是管理员，请检查 RTSS 是否安装完整）。".into());
        }
    }
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        touch_helper_hb(shm);
        if running().is_some() && rtss_window_ready() {
            break;
        }
        if Instant::now() >= deadline {
            return Err(if running().is_some() {
                "RTSS.exe 已运行，但主窗口未就绪；请手动打开一次 RTSS 后重试。".into()
            } else {
                "已尝试启动 RTSS.exe，但没有等到进程出现。".into()
            });
        }
        thread::sleep(Duration::from_millis(100));
    }
    thread::sleep(Duration::from_millis(350));
    Ok(())
}

fn apply_limit(shm: &Shm, api: &Api, dir: &Path, fps: i32) -> Result<(), String> {
    let fps = fps.max(0);
    unsafe {
        let empty = CString::new("").unwrap();
        (api.load_profile)(empty.as_ptr());
        let name = CString::new("FramerateLimit").unwrap();
        let mut cur: i32 = -1;
        if (api.get_prop)(name.as_ptr(), &mut cur as *mut i32 as *mut c_void, 4) == 0 {
            return Err("RTSS 没有返回 FramerateLimit 属性，版本可能不兼容。".into());
        }
        let mut val = fps;
        if (api.set_prop)(name.as_ptr(), &mut val as *mut i32 as *mut c_void, 4) == 0 {
            return Err("RTSS 拒绝写入 FramerateLimit。".into());
        }
        (api.save_profile)(empty.as_ptr());
        (api.update_profiles)();
    }
    // RTSS 未运行 / 权限不足时 SaveProfile 会静默失效，必须校验 Global 文件真实写入结果。
    let mut last = None;
    for _ in 0..15 {
        touch_helper_hb(shm);
        last = read_global_limit_from_disk(dir);
        if last == Some(fps) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(60));
    }
    Err(format!(
        "RTSS 没有把全局帧率上限保存为 {} FPS（配置文件当前值：{}）。请确认 RTSS 能正常打开、版本 ≥ 7.3.4 且未被安全软件拦截。",
        fps,
        last.map(|v| v.to_string()).unwrap_or_else(|| "未读到".into())
    ))
}

fn handle_request(
    shm: &Shm,
    api: &Api,
    dir: &Path,
    fps: i32,
    applied: &mut i32,
    touched: &mut bool,
    original: &mut Option<i32>,
) -> Result<(), String> {
    if fps <= 0 {
        if *touched {
            let restore = original.unwrap_or(0).max(0);
            let res = ensure_rtss_running(shm, dir).and_then(|_| apply_limit(shm, api, dir, restore));
            *applied = 0;
            match res {
                Ok(()) => {
                    *touched = false;
                    *original = None;
                    return Ok(());
                }
                Err(e) => return Err(format!("恢复 RTSS 原全局帧率上限（{}）失败：{}", restore, e)),
            }
        }
        *applied = 0;
        return Ok(());
    }

    if !*touched {
        *original = Some(read_global_limit_from_disk(dir).unwrap_or(0));
    }
    ensure_rtss_running(shm, dir)?;
    *touched = true;
    match apply_limit(shm, api, dir, fps) {
        Ok(()) => {
            *applied = fps;
            Ok(())
        }
        Err(e) => {
            // 原本未占用全局上限时，失败后立刻尝试恢复
            if *applied == 0 {
                let restore = original.unwrap_or(0).max(0);
                let _ = apply_limit(shm, api, dir, restore);
                *touched = false;
                *original = None;
            }
            Err(e)
        }
    }
}

/// 辅助进程入口：`GameToolbox.exe --rtss-helper`。
pub fn helper_main() {
    let Some(shm) = Shm::open_existing() else {
        return;
    };
    if shm.read_i32(OFF_MAGIC) != MAGIC {
        return;
    }
    let pid = unsafe { native::GetCurrentProcessId() } as i32;
    let now = unsafe { native::GetTickCount() } as i32;
    shm.write_i32(OFF_HELPER_PID, pid);
    shm.write_i32(OFF_HELPER_HB, now);

    let main_pid = shm.read_i32(OFF_MAIN_PID) as u32;
    let hmain = if main_pid != 0 && main_pid != pid as u32 {
        unsafe { native::OpenProcess(native::SYNCHRONIZE, 0, main_pid) }
    } else {
        std::ptr::null_mut()
    };

    let fail_start = |msg: &str| {
        shm.write_str(OFF_MSG, MSG_LEN, msg);
        shm.write_i32(OFF_HELPER_PID, 0);
        shm.write_i32(OFF_STATUS, STATUS_FAILED);
        if !hmain.is_null() {
            unsafe { native::CloseHandle(hmain) };
        }
    };

    if hmain.is_null() {
        fail_start("无法连接工具箱主进程，RTSS 辅助进程已退出。");
        return;
    }
    let Some(dir) = install_dir() else {
        fail_start("未检测到 RTSS 安装目录。");
        return;
    };
    let setup = (|| -> Result<Api, String> {
        ensure_rtss_running(&shm, &dir)?;
        load_api(&dir).ok_or_else(|| "加载 RTSS 接口失败（RTSSHooks64.dll 缺失或版本不兼容）。".to_string())
    })();
    let api = match setup {
        Ok(a) => a,
        Err(e) => {
            fail_start(&e);
            return;
        }
    };

    let mut applied = 0i32;
    let mut touched = false;
    let mut original: Option<i32> = None;
    let mut last_seq = shm.read_i32(OFF_REQ_SEQ);
    let mut last_check = Instant::now();
    shm.write_i32(OFF_ACTUAL_FPS, 0);
    shm.write_i32(OFF_RTSS_PID, running().unwrap_or(0) as i32);
    touch_helper_hb(&shm);
    shm.write_i32(OFF_STATUS, STATUS_READY);

    loop {
        shm.write_i32(OFF_HELPER_HB, unsafe { native::GetTickCount() } as i32);
        if !hmain.is_null() && unsafe { native::WaitForSingleObject(hmain, 0) } == native::WAIT_OBJECT_0 {
            break;
        }
        let seq = shm.read_i32(OFF_REQ_SEQ);
        if seq != last_seq {
            last_seq = seq;
            let fps = shm.read_i32(OFF_REQ_FPS).clamp(0, 240);
            shm.write_i32(OFF_STATUS, STATUS_APPLYING);
            let res = handle_request(&shm, &api, &dir, fps, &mut applied, &mut touched, &mut original);
            match res {
                Ok(()) => {
                    shm.write_i32(OFF_ACTUAL_FPS, applied);
                    shm.write_i32(OFF_RTSS_PID, running().unwrap_or(0) as i32);
                    shm.write_str(OFF_MSG, MSG_LEN, "");
                    shm.write_str(OFF_RUNTIME_ERR, MSG_LEN, "");
                    shm.write_i32(OFF_ACK_OK, 1);
                }
                Err(e) => {
                    shm.write_str(OFF_MSG, MSG_LEN, &e);
                    shm.write_str(OFF_RUNTIME_ERR, MSG_LEN, "");
                    shm.write_i32(OFF_ACK_OK, 0);
                }
            }
            touch_helper_hb(&shm);
            shm.write_i32(OFF_STATUS, STATUS_READY);
            shm.write_i32(OFF_ACK_SEQ, seq);
            last_check = Instant::now();
        } else if applied > 0 && last_check.elapsed() >= Duration::from_secs(1) {
            last_check = Instant::now();
            let need_reapply = running().is_none()
                || read_global_limit_from_disk(&dir) != Some(applied);
            if need_reapply {
                let res = ensure_rtss_running(&shm, &dir).and_then(|_| apply_limit(&shm, &api, &dir, applied));
                match res {
                    Ok(()) => {
                        shm.write_str(OFF_RUNTIME_ERR, MSG_LEN, "");
                        shm.write_i32(OFF_ACTUAL_FPS, applied);
                        shm.write_i32(OFF_RTSS_PID, running().unwrap_or(0) as i32);
                    }
                    Err(e) => {
                        shm.write_str(OFF_RUNTIME_ERR, MSG_LEN, &e);
                    }
                }
            }
        }
        thread::sleep(Duration::from_millis(50));
    }

    // 主进程退出 / 崩溃后恢复原本的全局帧率上限
    if touched {
        let restore = original.unwrap_or(0).max(0);
        if running().is_some() || ensure_rtss_running(&shm, &dir).is_ok() {
            let _ = apply_limit(&shm, &api, &dir, restore);
        }
    }
    shm.write_i32(OFF_HELPER_PID, 0);
    if !hmain.is_null() {
        unsafe { native::CloseHandle(hmain) };
    }
}
