//! 最底层 Win32 FFI：进程/窗口扫描、挂起/恢复、注入、共享内存、热键窗口、注册表等。
//! 不依赖任何 GUI 框架；全部是 unsafe extern "system" 声明 + 少量安全封装。
#![allow(non_snake_case, dead_code, clippy::missing_safety_doc)]

use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::OnceLock;

pub type HANDLE = *mut c_void;
pub type HWND = *mut c_void;
pub type BOOL = i32;
pub type DWORD = u32;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type HOOKPROC = unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT;
pub const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;

// ---------------- 权限位 ----------------
pub const PROCESS_TERMINATE: u32 = 0x0001;
pub const PROCESS_SUSPEND_RESUME: u32 = 0x0800;
pub const PROCESS_SET_INFORMATION: u32 = 0x0200;
pub const PROCESS_SET_QUOTA: u32 = 0x0100;
pub const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
pub const FRIDGE_ACCESS: u32 =
    PROCESS_SUSPEND_RESUME | PROCESS_SET_QUOTA | PROCESS_QUERY_INFORMATION;
pub const PROCESS_CREATE_THREAD: u32 = 0x0002;
pub const PROCESS_VM_OPERATION: u32 = 0x0008;
pub const PROCESS_VM_WRITE: u32 = 0x0020;
pub const PROCESS_VM_READ: u32 = 0x0010;
pub const INJECT_ACCESS: u32 = PROCESS_CREATE_THREAD
    | PROCESS_QUERY_INFORMATION
    | PROCESS_VM_OPERATION
    | PROCESS_VM_WRITE
    | PROCESS_VM_READ;
pub const SYNCHRONIZE: u32 = 0x0010_0000;

// ---------------- 内存 / 线程 常量 ----------------
pub const MEM_COMMIT: u32 = 0x1000;
pub const MEM_RESERVE: u32 = 0x2000;
pub const MEM_RELEASE: u32 = 0x8000;
pub const PAGE_READWRITE: u32 = 0x04;
pub const TH32CS_SNAPMODULE: u32 = 0x0000_0008;
pub const TH32CS_SNAPMODULE32: u32 = 0x0000_0010;
pub const TH32CS_SNAPTHREAD: u32 = 0x0000_0004;
pub const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
pub const THREAD_QUERY_LIMITED_INFORMATION: u32 = 0x0800;
pub const WAIT_TIME_OUT: u32 = 0x102;
pub const WAIT_OBJECT_0: u32 = 0;

// ---------------- 窗口常量 ----------------
pub const SW_MINIMIZE: i32 = 6;
pub const SW_RESTORE: i32 = 9;
pub const GW_OWNER: u32 = 4;
pub const GWL_EXSTYLE: i32 = -20;
pub const WS_EX_TOOLWINDOW: i32 = 0x0000_0080;
pub const DWMWA_CLOAKED: u32 = 14;
pub const MONITOR_DEFAULTTONEAREST: u32 = 2;
pub const ERROR_ALREADY_EXISTS: u32 = 183;
pub const WM_APP_RELOAD: u32 = 0x8001;
pub const WM_HOTKEY: u32 = 0x0312;
pub const MOD_NOREPEAT: u32 = 0x4000;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct MONITORINFO {
    cb_size: u32,
    rc_monitor: RECT,
    rc_work: RECT,
    dw_flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct FILETIME {
    low: u32,
    high: u32,
}

impl FILETIME {
    fn value(&self) -> u64 {
        ((self.high as u64) << 32) | self.low as u64
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PROCESS_MEMORY_COUNTERS {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MODULEENTRY32W {
    pub dw_size: u32,
    pub th32_module_id: u32,
    pub th32_process_id: u32,
    pub glblcnt_usage: u32,
    pub proccnt_usage: u32,
    pub mod_base_addr: *mut u8,
    pub mod_base_size: u32,
    pub h_module: *mut c_void,
    pub sz_module: [u16; 256],
    pub sz_exe_path: [u16; 260],
}

impl Default for MODULEENTRY32W {
    fn default() -> Self {
        let mut v: Self = unsafe { std::mem::zeroed() };
        v.dw_size = std::mem::size_of::<Self>() as u32;
        v
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PROCESSENTRY32W {
    pub dw_size: u32,
    pub cnt_usage: u32,
    pub th32_process_id: u32,
    pub th32_default_heap_id: usize,
    pub th32_module_id: u32,
    pub cnt_threads: u32,
    pub th32_parent_process_id: u32,
    pub pc_pri_class_base: i32,
    pub dw_flags: u32,
    pub sz_exe_file: [u16; 260],
}

impl Default for PROCESSENTRY32W {
    fn default() -> Self {
        let mut v: Self = unsafe { std::mem::zeroed() };
        v.dw_size = std::mem::size_of::<Self>() as u32;
        v
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct THREADENTRY32 {
    pub dw_size: u32,
    pub cnt_usage: u32,
    pub th32_thread_id: u32,
    pub th32_owner_process_id: u32,
    pub tp_base_pri: i32,
    pub tp_delta_pri: i32,
    pub dw_flags: u32,
}

impl Default for THREADENTRY32 {
    fn default() -> Self {
        let mut v: Self = unsafe { std::mem::zeroed() };
        v.dw_size = std::mem::size_of::<Self>() as u32;
        v
    }
}

#[repr(C)]
pub struct WNDCLASSEXW {
    pub cb_size: u32,
    pub style: u32,
    pub lpfn_wnd_proc: Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>,
    pub cb_cls_extra: i32,
    pub cb_wnd_extra: i32,
    pub h_instance: HANDLE,
    pub h_icon: HANDLE,
    pub h_cursor: HANDLE,
    pub hbr_background: HANDLE,
    pub lpsz_menu_name: *const u16,
    pub lpsz_class_name: *const u16,
    pub h_icon_sm: HANDLE,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub w_param: WPARAM,
    pub l_param: LPARAM,
    pub time: u32,
    pub pt: POINT,
    pub l_private: u32,
}

#[link(name = "kernel32")]
extern "system" {
    pub fn OpenProcess(access: u32, inherit: i32, pid: u32) -> HANDLE;
    pub fn TerminateProcess(h: HANDLE, exit_code: u32) -> BOOL;
    pub fn GetCurrentThreadId() -> u32;
    pub fn CloseHandle(h: HANDLE) -> BOOL;
    pub fn QueryFullProcessImageNameW(h: HANDLE, flags: u32, buf: *mut u16, size: *mut u32) -> BOOL;
    pub fn GetProcessTimes(
        h: HANDLE,
        creation: *mut FILETIME,
        exit: *mut FILETIME,
        kernel: *mut FILETIME,
        user: *mut FILETIME,
    ) -> BOOL;
    pub fn WaitForSingleObject(h: HANDLE, ms: u32) -> u32;
    pub fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> HANDLE;
    pub fn Module32FirstW(snap: HANDLE, entry: *mut MODULEENTRY32W) -> BOOL;
    pub fn Module32NextW(snap: HANDLE, entry: *mut MODULEENTRY32W) -> BOOL;
    pub fn Thread32First(snap: HANDLE, entry: *mut THREADENTRY32) -> BOOL;
    pub fn Thread32Next(snap: HANDLE, entry: *mut THREADENTRY32) -> BOOL;
    pub fn Process32FirstW(snap: HANDLE, entry: *mut PROCESSENTRY32W) -> BOOL;
    pub fn Process32NextW(snap: HANDLE, entry: *mut PROCESSENTRY32W) -> BOOL;
    pub fn CreateFileMappingW(
        file: HANDLE,
        attrs: *mut c_void,
        protect: u32,
        max_high: u32,
        max_low: u32,
        name: *const u16,
    ) -> HANDLE;
    pub fn OpenFileMappingW(access: u32, inherit: BOOL, name: *const u16) -> HANDLE;
    pub fn SetDllDirectoryW(path: *const u16) -> BOOL;
    pub fn MapViewOfFile(
        mapping: HANDLE,
        access: u32,
        offset_high: u32,
        offset_low: u32,
        bytes: usize,
    ) -> *mut c_void;
    pub fn UnmapViewOfFile(addr: *const c_void) -> BOOL;
    pub fn VirtualAllocEx(
        h: HANDLE,
        addr: *mut c_void,
        size: usize,
        alloc_type: u32,
        protect: u32,
    ) -> *mut c_void;
    pub fn VirtualFreeEx(h: HANDLE, addr: *mut c_void, size: usize, free_type: u32) -> BOOL;
    pub fn WriteProcessMemory(
        h: HANDLE,
        addr: *mut c_void,
        buf: *const c_void,
        size: usize,
        written: *mut usize,
    ) -> BOOL;
    pub fn ReadProcessMemory(
        h: HANDLE,
        addr: *const c_void,
        buf: *mut c_void,
        size: usize,
        read: *mut usize,
    ) -> BOOL;
    pub fn CreateRemoteThread(
        h: HANDLE,
        attrs: *mut c_void,
        stack_size: usize,
        start: *mut c_void,
        param: *mut c_void,
        flags: u32,
        tid: *mut u32,
    ) -> HANDLE;
    pub fn GetExitCodeThread(h: HANDLE, code: *mut u32) -> BOOL;
    pub fn IsWow64Process(h: HANDLE, wow: *mut BOOL) -> BOOL;
    pub fn CreateMutexW(attrs: *mut c_void, owner: BOOL, name: *const u16) -> HANDLE;
    pub fn GetLastError() -> u32;
    pub fn GetTickCount() -> u32;
    pub fn GetCurrentProcessId() -> u32;
    pub fn GetCurrentProcess() -> HANDLE;
    pub fn GetActiveProcessorCount(group: u16) -> u32;
    fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> BOOL;
    fn GlobalMemoryStatusEx(buf: *mut c_void) -> BOOL;
    pub fn LoadLibraryW(path: *const u16) -> HANDLE;
    pub fn GetModuleHandleW(name: *const u16) -> HANDLE;
    pub fn GetProcAddress(module: HANDLE, name: *const u8) -> *mut c_void;
}

#[link(name = "ntdll")]
extern "system" {
    pub fn NtSuspendProcess(h: HANDLE) -> i32;
    pub fn NtResumeProcess(h: HANDLE) -> i32;
    pub fn NtQueryInformationThread(
        h: HANDLE,
        class: u32,
        info: *mut c_void,
        len: u32,
        ret: *mut u32,
    ) -> i32;
    pub fn NtPowerInformation(
        information_level: u32,
        input_buffer: *mut c_void,
        input_length: u32,
        output_buffer: *mut c_void,
        output_length: u32,
    ) -> i32;
}

#[link(name = "user32")]
extern "system" {
    pub fn EnumWindows(
        cb: Option<unsafe extern "system" fn(HWND, LPARAM) -> BOOL>,
        lparam: LPARAM,
    ) -> BOOL;
    pub fn EnumChildWindows(
        parent: HWND,
        cb: Option<unsafe extern "system" fn(HWND, LPARAM) -> BOOL>,
        lparam: LPARAM,
    ) -> BOOL;
    pub fn GetClassNameW(h: HWND, buf: *mut u16, max: i32) -> i32;
    pub fn GetWindowTextW(h: HWND, buf: *mut u16, max: i32) -> i32;
    pub fn GetWindowThreadProcessId(h: HWND, pid: *mut u32) -> u32;
    pub fn GetWindow(h: HWND, cmd: u32) -> HWND;
    pub fn GetWindowLongW(h: HWND, index: i32) -> i32;
    pub fn GetWindowRect(h: HWND, rect: *mut RECT) -> BOOL;
    pub fn MonitorFromWindow(h: HWND, flags: u32) -> HANDLE;
    pub fn EnumDisplayMonitors(
        hdc: HANDLE,
        clip: *const RECT,
        cb: Option<unsafe extern "system" fn(HANDLE, HANDLE, *mut RECT, LPARAM) -> BOOL>,
        lparam: LPARAM,
    ) -> BOOL;
    pub fn GetMonitorInfoW(mon: HANDLE, info: *mut MONITORINFO) -> BOOL;
    pub fn IsWindowVisible(h: HWND) -> BOOL;
    pub fn IsIconic(h: HWND) -> BOOL;
    pub fn IsWindow(h: HWND) -> BOOL;
    pub fn ShowWindowAsync(h: HWND, cmd: i32) -> BOOL;
    pub fn GetForegroundWindow() -> HWND;
    pub fn SetForegroundWindow(h: HWND) -> BOOL;
    pub fn AttachThreadInput(id_attach: u32, id_attach_to: u32, f_attach: BOOL) -> BOOL;
    pub fn BringWindowToTop(h: HWND) -> BOOL;
    pub fn SetActiveWindow(h: HWND) -> HWND;
    pub fn OpenThread(access: u32, inherit: BOOL, tid: u32) -> HANDLE;
    pub fn MessageBoxW(h: HWND, text: *const u16, caption: *const u16, flags: u32) -> i32;
    pub fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
    pub fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: HWND,
        menu: HANDLE,
        instance: HANDLE,
        param: *mut c_void,
    ) -> HWND;
    pub fn DefWindowProcW(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT;
    pub fn RegisterHotKey(h: HWND, id: i32, mods: u32, vk: u32) -> BOOL;
    pub fn UnregisterHotKey(h: HWND, id: i32) -> BOOL;
    pub fn GetAsyncKeyState(v_key: i32) -> i16;
    pub fn SetWindowsHookExW(id_hook: i32, lpfn: HOOKPROC, h_mod: HANDLE, thread_id: u32) -> HANDLE;
    pub fn UnhookWindowsHookEx(hhk: HANDLE) -> BOOL;
    pub fn CallNextHookEx(hhk: HANDLE, n_code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT;
    pub fn GetMessageW(msg: *mut MSG, h: HWND, min: u32, max: u32) -> BOOL;
    pub fn TranslateMessage(msg: *const MSG) -> BOOL;
    pub fn DispatchMessageW(msg: *const MSG) -> LRESULT;
    pub fn PostMessageW(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> BOOL;
    pub fn PostQuitMessage(code: i32);
}

#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        hkey: HANDLE,
        subkey: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
    fn RegOpenKeyExW(
        hkey: HANDLE,
        subkey: *const u16,
        options: u32,
        sam_desired: u32,
        result: *mut HANDLE,
    ) -> i32;
    fn RegEnumKeyExW(
        hkey: HANDLE,
        index: u32,
        name: *mut u16,
        name_len: *mut u32,
        reserved: *mut u32,
        class: *mut u16,
        class_len: *mut u32,
        last_write_time: *mut c_void,
    ) -> i32;
    fn RegSetValueExW(
        hkey: HANDLE,
        value_name: *const u16,
        reserved: u32,
        kind: u32,
        data: *const u8,
        cb_data: u32,
    ) -> i32;
    fn RegDeleteValueW(hkey: HANDLE, value_name: *const u16) -> i32;
    fn RegCloseKey(hkey: HANDLE) -> i32;
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

pub fn file_name_of(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

pub fn stem_lower(name: &str) -> String {
    let n = file_name_of(name).to_lowercase();
    n.strip_suffix(".exe").map(|s| s.to_string()).unwrap_or(n)
}

fn dynamic_fn(dll: &str, name: &str) -> Option<*mut c_void> {
    unsafe {
        // 已加载的模块直接用现有句柄，避免反复 LoadLibraryW 累加引用计数
        let mut h = GetModuleHandleW(wide(dll).as_ptr());
        if h.is_null() {
            h = LoadLibraryW(wide(dll).as_ptr());
        }
        if h.is_null() {
            return None;
        }
        let p = GetProcAddress(h, wide_bytes(name).as_ptr());
        if p.is_null() {
            None
        } else {
            Some(p)
        }
    }
}

fn wide_bytes(s: &str) -> Vec<u8> {
    s.bytes().chain(std::iter::once(0)).collect()
}

pub fn wide_bytes_pub(s: &str) -> Vec<u8> {
    wide_bytes(s)
}

pub fn message_box(text: &str, title: &str) {
    unsafe {
        MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide(title).as_ptr(), 0x40);
    }
}

/// 单实例互斥体（句柄保留到进程结束）。
pub fn acquire_single_instance() -> bool {
    static KEEP: OnceLock<usize> = OnceLock::new();
    unsafe {
        let h = CreateMutexW(std::ptr::null_mut(), 0, wide("GameToolbox_SingleInstance_9F2A31").as_ptr());
        KEEP.get_or_init(|| h as usize);
        if h.is_null() {
            return true;
        }
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

// ------------------------------------------------------------ 进程信息

pub fn get_executable_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(h);
        if ok == 0 || size == 0 {
            return None;
        }
        Some(from_wide(&buf[..(size as usize).min(buf.len())]))
    }
}

/// 进程名（与 .NET Process.ProcessName 一致：不含 .exe，保留原始大小写）。
pub fn process_name(pid: u32) -> Option<String> {
    let path = get_executable_path(pid)?;
    let f = file_name_of(&path);
    let stem = f
        .strip_suffix(".exe")
        .or_else(|| f.strip_suffix(".EXE"))
        .unwrap_or(&f);
    if stem.is_empty() {
        None
    } else {
        Some(stem.to_string())
    }
}

pub fn process_working_set(pid: u32) -> u64 {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return 0;
        }
        let mut out: u64 = 0;
        if let Some(p) = dynamic_fn("kernel32.dll", "K32GetProcessMemoryInfo") {
            let f: unsafe extern "system" fn(HANDLE, *mut PROCESS_MEMORY_COUNTERS, u32) -> BOOL =
                std::mem::transmute(p);
            let mut pmc = PROCESS_MEMORY_COUNTERS {
                cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                ..Default::default()
            };
            if f(h, &mut pmc, pmc.cb) != 0 {
                out = pmc.working_set_size as u64;
            }
        }
        CloseHandle(h);
        out
    }
}

/// 进程创建时间（.NET DateTime.UtcNow.Ticks 口径：1601 起的 FILETIME 加 621355968000000000 偏移）。
pub fn process_start_ticks(pid: u32) -> Option<i64> {
    const EPOCH_DIFF: i64 = 504_911_232_000_000_000;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut c = FILETIME::default();
        let mut e = FILETIME::default();
        let mut k = FILETIME::default();
        let mut u = FILETIME::default();
        let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u);
        CloseHandle(h);
        if ok == 0 || c.value() == 0 {
            None
        } else {
            c.value().checked_add(EPOCH_DIFF as u64).map(|v| v as i64)
        }
    }
}

/// 结束任务（等价任务管理器「结束任务」）：TerminateProcess 并短暂等待进程退出。
pub fn terminate_process(pid: u32) -> Result<(), String> {
    if pid == 0 {
        return Err("无效的进程 PID。".into());
    }
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE | SYNCHRONIZE, 0, pid);
        if h.is_null() {
            let e = GetLastError();
            // Win32 87 = ERROR_INVALID_PARAMETER：进程已经不存在，按已结束处理
            if e == 87 {
                return Ok(());
            }
            return Err(format!(
                "无法获取进程句柄（Win32={}），可能需要管理员权限。",
                e
            ));
        }
        let ok = TerminateProcess(h, 1);
        let err = if ok == 0 { GetLastError() } else { 0 };
        if ok != 0 {
            WaitForSingleObject(h, 1500);
        }
        CloseHandle(h);
        if ok == 0 {
            Err(format!(
                "结束任务失败（Win32={}），可能需要管理员权限。",
                err
            ))
        } else {
            Ok(())
        }
    }
}

pub fn is_process_alive(pid: u32, expected_name: &str) -> bool {
    if pid <= 0 {
        return false;
    }
    unsafe {
        let h = OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let w = WaitForSingleObject(h, 0);
        CloseHandle(h);
        if w != WAIT_TIME_OUT {
            return false; // 已退出
        }
    }
    if expected_name.is_empty() {
        return true;
    }
    match process_name(pid) {
        Some(n) => n.eq_ignore_ascii_case(expected_name),
        None => false,
    }
}

/// 按 exe 名找运行中的进程（如 "RTSS.exe"），返回 PID。
pub fn find_process_by_exe(exe_name: &str) -> Option<u32> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut e = PROCESSENTRY32W::default();
        let mut found = None;
        if Process32FirstW(snap, &mut e) != 0 {
            loop {
                let name = from_wide(&e.sz_exe_file);
                if name.eq_ignore_ascii_case(exe_name) {
                    found = Some(e.th32_process_id);
                    break;
                }
                if Process32NextW(snap, &mut e) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        found
    }
}

/// 全量进程快照条目（Toolhelp 进程名 + 可读时的完整 exe 路径 / 工作集）。
#[derive(Clone, Debug, Default)]
pub struct ProcessInfo {
    pub pid: u32,
    /// 快照中的 exe 文件名（含 .exe，保留原始大小写）。
    pub name: String,
    /// 完整 exe 路径；受保护 / 跨权限进程可能为空。
    pub exe_path: String,
    pub memory: u64,
    /// 进程累计 CPU 时间（内核 + 用户，100ns 单位）；无法读取时为 0。
    pub cpu_time: u64,
}

/// 枚举全部进程（一次 Toolhelp 快照 + 逐进程查询路径与工作集）。
/// 供后台扫描线程调用，不依赖 WMI / 驱动。
pub fn list_processes() -> Vec<ProcessInfo> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mem_fn = dynamic_fn("kernel32.dll", "K32GetProcessMemoryInfo");
        let mut e = PROCESSENTRY32W::default();
        if Process32FirstW(snap, &mut e) != 0 {
            loop {
                let pid = e.th32_process_id;
                let name = from_wide(&e.sz_exe_file);
                if pid != 0 && !name.is_empty() {
                    let mut exe_path = String::new();
                    let mut memory = 0u64;
                    let mut cpu_time = 0u64;
                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                    if !h.is_null() {
                        let mut buf = [0u16; 1024];
                        let mut size = buf.len() as u32;
                        if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size) != 0
                            && size > 0
                        {
                            exe_path = from_wide(&buf[..(size as usize).min(buf.len())]);
                        }
                        let mut ct = FILETIME::default();
                        let mut et = FILETIME::default();
                        let mut kt = FILETIME::default();
                        let mut ut = FILETIME::default();
                        if GetProcessTimes(h, &mut ct, &mut et, &mut kt, &mut ut) != 0 {
                            cpu_time = kt.value().saturating_add(ut.value());
                        }
                        if let Some(p) = mem_fn {
                            let f: unsafe extern "system" fn(
                                HANDLE,
                                *mut PROCESS_MEMORY_COUNTERS,
                                u32,
                            ) -> BOOL = std::mem::transmute(p);
                            let mut pmc = PROCESS_MEMORY_COUNTERS {
                                cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                                ..Default::default()
                            };
                            if f(h, &mut pmc, pmc.cb) != 0 {
                                memory = pmc.working_set_size as u64;
                            }
                        }
                        CloseHandle(h);
                    }
                    out.push(ProcessInfo {
                        pid,
                        name,
                        exe_path,
                        memory,
                        cpu_time,
                    });
                }
                if Process32NextW(snap, &mut e) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    out
}

/// 所有线程都处于挂起状态（NtQueryInformationThread ThreadSuspendCount=35）→ 真正冻结。
pub fn is_effectively_suspended(pid: u32) -> bool {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut total = 0u32;
        let mut suspended = 0u32;
        let mut e = THREADENTRY32::default();
        if Thread32First(snap, &mut e) != 0 {
            loop {
                if e.th32_owner_process_id == pid {
                    total += 1;
                    let th = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, e.th32_thread_id);
                    if !th.is_null() {
                        let mut count: u32 = 0;
                        let st = NtQueryInformationThread(
                            th,
                            35, // ThreadSuspendCount
                            &mut count as *mut u32 as *mut c_void,
                            4,
                            std::ptr::null_mut(),
                        );
                        if st >= 0 && count > 0 {
                            suspended += 1;
                        }
                        CloseHandle(th);
                    }
                }
                if Thread32Next(snap, &mut e) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        total > 0 && suspended == total
    }
}

// ------------------------------------------------------------ 窗口扫描

#[derive(Clone, Debug, Default)]
pub struct RawWindow {
    pub pid: u32,
    pub hwnd: HWND,
    pub title: String,
    pub rect: RECT,
    pub fullscreen: bool,
    pub foreground: bool,
}

#[derive(Clone, Debug, Default)]
pub struct WindowEntry {
    pub pid: u32,
    pub name: String,
    pub title: String,
    pub exe_path: String,
    pub ws: u64,
    pub fullscreen: bool,
    pub is_foreground: bool,
    /// 窗口是否已最小化（游戏库命中的游戏 / 仍然“像游戏”的进程会保留在列表里）
    pub minimized: bool,
    /// Monitor 根据已安装游戏库（Steam / Epic / GOG / Xbox）标注
    pub known_game: bool,
    pub platform: String,
    pub area: i64,
}

impl WindowEntry {
    pub fn display_title(&self) -> String {
        if self.title.trim().is_empty() {
            self.name.clone()
        } else {
            self.title.clone()
        }
    }
}

fn window_title(h: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 512];
        let len = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
        if len <= 0 {
            String::new()
        } else {
            from_wide(&buf[..len as usize])
        }
    }
}

fn window_class(h: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 128];
        let len = GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32);
        if len <= 0 {
            String::new()
        } else {
            from_wide(&buf[..len as usize])
        }
    }
}

fn is_cloaked(h: HWND) -> bool {
    static FN: OnceLock<Option<usize>> = OnceLock::new();
    let f = FN.get_or_init(|| {
        dynamic_fn("dwmapi.dll", "DwmGetWindowAttribute").map(|p| p as usize)
    });
    let Some(p) = f else { return false };
    unsafe {
        let func: unsafe extern "system" fn(HWND, u32, *mut c_void, u32) -> i32 =
            std::mem::transmute(*p);
        let mut cloaked: u32 = 0;
        func(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4) == 0 && cloaked != 0
    }
}

pub fn is_fullscreen(h: HWND, r: &RECT) -> bool {
    unsafe {
        let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        if mon.is_null() {
            return false;
        }
        let mut mi = MONITORINFO {
            cb_size: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return false;
        }
        r.left <= mi.rc_monitor.left + 2
            && r.top <= mi.rc_monitor.top + 2
            && r.right >= mi.rc_monitor.right - 2
            && r.bottom >= mi.rc_monitor.bottom - 2
    }
}

/// UWP 窗口的顶层窗口属于 ApplicationFrameHost，真正运行游戏的是子窗口
/// `Windows.UI.Core.CoreWindow` 所属的进程。参考 Handheld Companion 的
/// FindHostedProcess 与 HaloDeck 的 IsForegroundXboxOrGamingShell 做法。
fn hosted_uwp_pid(h: HWND, frame_pid: u32, self_pid: u32) -> Option<u32> {
    struct Ctx {
        frame_pid: u32,
        self_pid: u32,
        core_pid: u32,
        any_pid: u32,
    }
    unsafe extern "system" fn cb(child: HWND, lp: LPARAM) -> BOOL {
        let ctx = &mut *(lp as *mut Ctx);
        unsafe {
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(child, &mut pid);
            if pid == 0 || pid == ctx.frame_pid || pid == ctx.self_pid {
                return 1;
            }
            if ctx.any_pid == 0 {
                ctx.any_pid = pid;
            }
            if ctx.core_pid == 0
                && window_class(child).eq_ignore_ascii_case("Windows.UI.Core.CoreWindow")
            {
                ctx.core_pid = pid;
            }
            1
        }
    }
    let mut ctx = Ctx {
        frame_pid,
        self_pid,
        core_pid: 0,
        any_pid: 0,
    };
    unsafe {
        EnumChildWindows(h, Some(cb), &mut ctx as *mut Ctx as LPARAM);
    }
    if ctx.core_pid != 0 {
        Some(ctx.core_pid)
    } else if ctx.any_pid != 0 {
        Some(ctx.any_pid)
    } else {
        None
    }
}

pub fn is_protected_name(name: &str) -> bool {
    const PROTECTED: &[&str] = &[
        "system", "idle", "registry", "smss", "csrss", "wininit", "winlogon", "services",
        "lsass", "svchost", "dwm", "explorer", "fontdrvhost", "sihost", "taskhostw", "ctfmon",
        "conhost", "gamefridge",
    ];
    PROTECTED.iter().any(|p| p.eq_ignore_ascii_case(name))
}

pub fn hidden_window_names() -> HashSet<String> {
    const HIDDEN: &[&str] = &[
        "system", "idle", "registry", "memcompression", "smss", "csrss", "wininit",
        "winlogon", "services", "lsass", "svchost", "dwm", "explorer", "fontdrvhost",
        "sihost", "taskhostw", "ctfmon", "conhost", "audiodg", "dllhost", "runtimebroker",
        "searchhost", "searchapp", "shellexperiencehost", "startmenuexperiencehost",
        "textinputhost", "applicationframehost", "lockapp", "widgets", "widgetservice",
        "systemsettings", "gamefridge", "gametoolbox", "backgroundtaskhost", "taskmgr",
        "cmd", "powershell", "pwsh", "windowsterminal", "openconsole",
        // Xbox / Game Bar 外壳（Win11 Xbox 全屏体验、ROG Xbox Ally 默认前端等）
        "xbox", "xboxapp", "xboxpcapp", "xboxpcappft", "xboxgamebar", "xboxgamebarwidgets",
        "gamebar", "gamebarftserver", "gamebarpresencewriter", "xboxgameoverlay",
        "gamingservices", "gamingservicesui", "shellhost",
    ];
    HIDDEN.iter().map(|s| s.to_string()).collect()
}

/// 扫描“可冻结 / 可识别的窗口进程”：可见、非工具窗、有标题、非系统目录、不在隐藏名单。
/// 非最小化窗口照旧过滤；最小化窗口也会记录（标记 minimized，不判断全屏/面积），
/// 由 Monitor 结合游戏库与“像游戏”规则决定是否保留（游戏最小化后仍可当目标）。
/// UWP 窗口会解析成真正的应用进程（不再因为 ApplicationFrameHost 被整体丢弃）。
pub fn scan_game_windows(hidden: &HashSet<String>) -> Vec<WindowEntry> {
    struct EnumCtx {
        fg_hwnd: HWND,
        fg_pid: u32,
        self_pid: u32,
        hidden: *const HashSet<String>,
        out: Vec<WindowEntry>,
    }

    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        let ctx = &mut *(lp as *mut EnumCtx);
        let hidden = &*ctx.hidden;
        unsafe {
            if IsWindowVisible(h) == 0 {
                return 1;
            }
            if !GetWindow(h, GW_OWNER).is_null() {
                return 1;
            }
            if (GetWindowLongW(h, GWL_EXSTYLE) & WS_EX_TOOLWINDOW) != 0 {
                return 1;
            }
            if is_cloaked(h) {
                return 1;
            }
            let minimized = IsIconic(h) != 0;
            let mut r = RECT::default();
            let mut fullscreen = false;
            let mut area: i64 = 0;
            if !minimized {
                if GetWindowRect(h, &mut r) == 0 {
                    return 1;
                }
                let w = r.right - r.left;
                let hh = r.bottom - r.top;
                if w < 160 || hh < 90 {
                    return 1;
                }
                area = (w as i64) * (hh as i64);
                fullscreen = is_fullscreen(h, &r);
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(h, &mut pid);
            if pid == 0 || pid == ctx.self_pid {
                return 1;
            }
            // UWP：把 ApplicationFrameHost 宿主窗口还原成真正应用的进程
            if window_class(h).eq_ignore_ascii_case("ApplicationFrameWindow") {
                match hosted_uwp_pid(h, pid, ctx.self_pid) {
                    Some(real) => pid = real,
                    None => return 1,
                }
                if pid == ctx.self_pid {
                    return 1;
                }
            }
            let title = window_title(h);
            if title.trim().is_empty() {
                return 1;
            }
            let is_fg = h == ctx.fg_hwnd || pid == ctx.fg_pid;
            if let Some(existing) = ctx.out.iter_mut().find(|e| e.pid == pid) {
                // 只在“非最小化且（原来最小化 或 面积更大）”时替换主窗口信息
                if !minimized && (existing.minimized || area > existing.area) {
                    existing.area = area;
                    existing.title = title;
                    existing.fullscreen = fullscreen;
                    existing.minimized = false;
                }
                if is_fg && !minimized {
                    existing.is_foreground = true;
                }
                return 1;
            }
            let Some(name) = process_name(pid) else { return 1 };
            let lower = name.to_lowercase();
            if is_protected_name(&lower) || hidden.contains(&lower) {
                return 1;
            }
            let path = get_executable_path(pid).unwrap_or_default();
            if path.to_lowercase().contains("\\windows\\") {
                return 1;
            }
            let ws = process_working_set(pid);
            ctx.out.push(WindowEntry {
                pid,
                name,
                title,
                exe_path: path,
                ws,
                fullscreen,
                is_foreground: is_fg && !minimized,
                minimized,
                known_game: false,
                platform: String::new(),
                area,
            });
            1
        }
    }

    let fg_hwnd = unsafe { GetForegroundWindow() };
    let fg_pid = unsafe {
        if fg_hwnd.is_null() {
            0
        } else {
            let mut p: u32 = 0;
            GetWindowThreadProcessId(fg_hwnd, &mut p);
            p
        }
    };
    let mut ctx = EnumCtx {
        fg_hwnd,
        fg_pid,
        self_pid: unsafe { GetCurrentProcessId() },
        hidden: hidden as *const _,
        out: Vec::new(),
    };
    unsafe {
        EnumWindows(Some(cb), &mut ctx as *mut EnumCtx as LPARAM);
    }
    let mut out = ctx.out;
    out.sort_by(|a, b| {
        b.is_foreground
            .cmp(&a.is_foreground)
            .then(b.fullscreen.cmp(&a.fullscreen))
            .then(a.minimized.cmp(&b.minimized))
            .then(b.ws.cmp(&a.ws))
    });
    out
}

pub fn find_main_window(pid: u32) -> HWND {
    struct Ctx {
        pid: u32,
        best_visible: HWND,
        best_any: HWND,
    }
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        let ctx = &mut *(lp as *mut Ctx);
        unsafe {
            let mut p: u32 = 0;
            GetWindowThreadProcessId(h, &mut p);
            if p != ctx.pid {
                return 1;
            }
            if !GetWindow(h, GW_OWNER).is_null() {
                return 1;
            }
            if IsWindowVisible(h) != 0 || IsIconic(h) != 0 {
                if ctx.best_visible.is_null() {
                    ctx.best_visible = h;
                }
            }
            if ctx.best_any.is_null() {
                ctx.best_any = h;
            }
            if !ctx.best_visible.is_null() { 0 } else { 1 }
        }
    }
    let mut ctx = Ctx {
        pid,
        best_visible: std::ptr::null_mut(),
        best_any: std::ptr::null_mut(),
    };
    unsafe {
        EnumWindows(Some(cb), &mut ctx as *mut Ctx as LPARAM);
    }
    if !ctx.best_visible.is_null() {
        ctx.best_visible
    } else {
        ctx.best_any
    }
}

pub fn window_title_of(h: HWND) -> String {
    window_title(h)
}

pub fn set_foreground(h: HWND) {
    unsafe {
        SetForegroundWindow(h);
    }
}

pub fn show_window_async(h: HWND, cmd: i32) {
    unsafe {
        ShowWindowAsync(h, cmd);
    }
}

pub fn is_window(h: HWND) -> bool {
    unsafe { !h.is_null() && IsWindow(h) != 0 }
}

pub fn is_iconic(h: HWND) -> bool {
    unsafe { !h.is_null() && IsIconic(h) != 0 }
}

// ------------------------------------------------------------ 冻结/注入底层

pub fn empty_working_set(h: HANDLE) -> bool {
    static FN: OnceLock<Option<usize>> = OnceLock::new();
    let f = FN.get_or_init(|| dynamic_fn("kernel32.dll", "K32EmptyWorkingSet").map(|p| p as usize));
    let Some(p) = f else { return false };
    unsafe {
        let func: unsafe extern "system" fn(HANDLE) -> BOOL = std::mem::transmute(*p);
        func(h) != 0
    }
}

/// v5.0：面板收起 / 启动动画结束后，把本进程工作集里暂时不用的页换出（只减工作集，不改变逻辑内存）。
/// 重新呼出面板时页面会按需软缺页回来，字体与界面绘制正常。
pub fn trim_own_working_set() -> bool {
    unsafe { empty_working_set(GetCurrentProcess()) }
}

// ------------------------------------------------------------ 共享内存

pub fn create_file_mapping(name: &str, size: u32) -> HANDLE {
    unsafe {
        CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            std::ptr::null_mut(),
            PAGE_READWRITE,
            0,
            size,
            wide(name).as_ptr(),
        )
    }
}

pub fn open_file_mapping(name: &str, access: u32) -> HANDLE {
    unsafe { OpenFileMappingW(access, 0, wide(name).as_ptr()) }
}

pub fn set_dll_directory(dir: &str) -> bool {
    unsafe { SetDllDirectoryW(wide(dir).as_ptr()) != 0 }
}

// ------------------------------------------------------------ 注册表

const HKEY_CURRENT_USER: usize = 0x8000_0001;
const HKEY_LOCAL_MACHINE: usize = 0x8000_0002;

fn reg_read(root: usize, subkey: &str, value_name: &str) -> Option<String> {
    unsafe {
        let mut buf = [0u16; 2048];
        let mut size = (buf.len() * 2) as u32;
        // RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ：自动展开 %ProgramData% 一类的环境变量
        let rc = RegGetValueW(
            root as HANDLE,
            wide(subkey).as_ptr(),
            wide(value_name).as_ptr(),
            0x0000_0002 | 0x0000_0004,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut c_void,
            &mut size,
        );
        if rc != 0 {
            return None;
        }
        let s = from_wide(&buf);
        if s.trim().is_empty() {
            None
        } else {
            Some(s)
        }
    }
}

pub fn reg_read_hklm(subkey: &str, value_name: &str) -> Option<String> {
    reg_read(HKEY_LOCAL_MACHINE, subkey, value_name)
}

pub fn reg_read_hklm_dword(subkey: &str, value_name: &str) -> Option<u32> {
    unsafe {
        let mut val: u32 = 0;
        let mut size = 4u32;
        let rc = RegGetValueW(
            HKEY_LOCAL_MACHINE as HANDLE,
            wide(subkey).as_ptr(),
            wide(value_name).as_ptr(),
            0x0000_0010, // RRF_RT_REG_DWORD
            std::ptr::null_mut(),
            &mut val as *mut u32 as *mut c_void,
            &mut size,
        );
        if rc == 0 && val > 0 { Some(val) } else { None }
    }
}

/// CPU 标称频率（MHz），来自注册表 ~MHz（Z1 Extreme 约 3300）。
pub fn nominal_cpu_mhz() -> Option<u32> {
    reg_read_hklm_dword("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", "~MHz")
}

pub fn reg_read_hkcu(subkey: &str, value_name: &str) -> Option<String> {
    reg_read(HKEY_CURRENT_USER, subkey, value_name)
}

// ---------------- 开机自启（当前用户 Run 注册表项，无需管理员权限） ----------------

const AUTOSTART_RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const AUTOSTART_VALUE_NAME: &str = "GameToolbox";

/// 写入 Run 项的完整命令行：`"<当前 exe>" --autostart`（开机启动时静默驻留托盘，不播启动提示）。
pub fn autostart_command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\" --autostart", exe.to_string_lossy()))
}

pub fn autostart_enabled() -> bool {
    reg_read_hkcu(AUTOSTART_RUN_KEY, AUTOSTART_VALUE_NAME).is_some()
}

/// 注册表里的启动命令是否仍指向当前 exe（程序被移动目录后需要刷新）。
pub fn autostart_is_current() -> bool {
    match (reg_read_hkcu(AUTOSTART_RUN_KEY, AUTOSTART_VALUE_NAME), autostart_command()) {
        (Some(reg), Some(cur)) => reg == cur,
        _ => false,
    }
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    let cmd = if on {
        Some(autostart_command().ok_or_else(|| "无法获取当前程序路径".to_string())?)
    } else {
        None
    };
    unsafe {
        let mut hkey: HANDLE = std::ptr::null_mut();
        // KEY_SET_VALUE = 0x0002（Run 项已存在，HKCU 下普通权限可写）
        let rc = RegOpenKeyExW(
            HKEY_CURRENT_USER as HANDLE,
            wide(AUTOSTART_RUN_KEY).as_ptr(),
            0,
            0x0002,
            &mut hkey,
        );
        if rc != 0 || hkey.is_null() {
            return Err(format!("打开启动项失败（Win32={}）", rc));
        }
        let rc = if let Some(cmd) = cmd {
            let data: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
            RegSetValueExW(
                hkey,
                wide(AUTOSTART_VALUE_NAME).as_ptr(),
                0,
                1, // REG_SZ
                data.as_ptr() as *const u8,
                (data.len() * 2) as u32,
            )
        } else {
            RegDeleteValueW(hkey, wide(AUTOSTART_VALUE_NAME).as_ptr())
        };
        RegCloseKey(hkey);
        if rc != 0 && !(!on && rc == 2) {
            return Err(format!(
                "{}启动项失败（Win32={}）",
                if on { "写入" } else { "删除" },
                rc
            ));
        }
        Ok(())
    }
}

/// 系统物理内存（已用字节, 总量字节）；取不到时返回 None。
pub fn system_memory_usage() -> Option<(u64, u64)> {
    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }
    let mut m = MemoryStatusEx {
        dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut m as *mut MemoryStatusEx as *mut c_void) };
    if ok == 0 || m.ull_total_phys == 0 {
        return None;
    }
    let avail = m.ull_avail_phys.min(m.ull_total_phys);
    Some((m.ull_total_phys - avail, m.ull_total_phys))
}

/// 枚举 HKLM 某个键下的直接子键名（用于 GOG 游戏列表）。
pub fn reg_enum_subkeys_hklm(subkey: &str) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let mut hkey: HANDLE = std::ptr::null_mut();
        // KEY_READ = KEY_QUERY_VALUE | KEY_ENUMERATE_SUB_KEYS | KEY_NOTIFY | READ_CONTROL
        let rc = RegOpenKeyExW(
            HKEY_LOCAL_MACHINE as HANDLE,
            wide(subkey).as_ptr(),
            0,
            0x20019,
            &mut hkey,
        );
        if rc != 0 || hkey.is_null() {
            return out;
        }
        let mut index: u32 = 0;
        loop {
            let mut buf = [0u16; 256];
            let mut len = buf.len() as u32;
            let rc = RegEnumKeyExW(
                hkey,
                index,
                buf.as_mut_ptr(),
                &mut len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if rc != 0 {
                break;
            }
            let name = from_wide(&buf[..(len as usize).min(buf.len())]);
            if !name.is_empty() {
                out.push(name);
            }
            index = index.wrapping_add(1);
            if index > 4096 {
                break;
            }
        }
        RegCloseKey(hkey);
    }
    out
}

/// 最小化启动外部程序（ShellExecuteW + SW_SHOWMINNOACTIVE=7）。
pub fn shell_execute_minimized(exe: &str, dir: &str) -> bool {
    static FN: OnceLock<Option<usize>> = OnceLock::new();
    let f = FN.get_or_init(|| dynamic_fn("shell32.dll", "ShellExecuteW").map(|p| p as usize));
    let Some(p) = f else { return false };
    unsafe {
        let func: unsafe extern "system" fn(
            HWND,
            *const u16,
            *const u16,
            *const u16,
            *const u16,
            i32,
        ) -> HANDLE = std::mem::transmute(*p);
        let h = func(
            std::ptr::null_mut(),
            wide("open").as_ptr(),
            wide(exe).as_ptr(),
            std::ptr::null(),
            wide(dir).as_ptr(),
            7, // SW_SHOWMINNOACTIVE
        );
        (h as usize) > 32
    }
}
/// 以管理员身份启动程序（ShellExecuteW + runas，UAC 授权由系统弹窗完成）。
pub fn shell_execute_runas(exe: &str, args: &str) -> bool {
    static FN: OnceLock<Option<usize>> = OnceLock::new();
    let f = FN.get_or_init(|| dynamic_fn("shell32.dll", "ShellExecuteW").map(|p| p as usize));
    let Some(p) = f else { return false };
    unsafe {
        let func: unsafe extern "system" fn(
            HWND,
            *const u16,
            *const u16,
            *const u16,
            *const u16,
            i32,
        ) -> HANDLE = std::mem::transmute(*p);
        let h = func(
            std::ptr::null_mut(),
            wide("runas").as_ptr(),
            wide(exe).as_ptr(),
            wide(args).as_ptr(),
            std::ptr::null(),
            0, // SW_HIDE
        );
        (h as usize) > 32
    }
}

/// 用系统默认关联程序打开文件 / 文件夹（等价于资源管理器里双击该文件）。
pub fn shell_open_file(path: &str) -> bool {
    shell_open_file_args(path, "")
}

/// 同 shell_open_file，可附带启动参数（文件夹忽略参数；exe / 脚本 / 快捷方式按 ShellExecute 语义传入）。
pub fn shell_open_file_args(path: &str, args: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    static FN: OnceLock<Option<usize>> = OnceLock::new();
    let f = FN.get_or_init(|| dynamic_fn("shell32.dll", "ShellExecuteW").map(|p| p as usize));
    let Some(p) = *f else { return false };
    let verb = wide("open");
    let file = wide(path);
    let is_dir = std::path::Path::new(path).is_dir();
    let dir = std::path::Path::new(path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| wide(&p.to_string_lossy()));
    let dir_ptr = dir.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null());
    let args_trim = args.trim();
    let params = if is_dir || args_trim.is_empty() {
        None
    } else {
        Some(wide(args_trim))
    };
    let params_ptr = params.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null());
    unsafe {
        let func: unsafe extern "system" fn(
            HWND,
            *const u16,
            *const u16,
            *const u16,
            *const u16,
            i32,
        ) -> HANDLE = std::mem::transmute(p);
        let h = func(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            params_ptr,
            dir_ptr,
            1, // SW_SHOWNORMAL
        );
        (h as usize) > 32
    }
}

#[repr(C)]
struct OPENFILENAMEW {
    l_struct_size: u32,
    hwnd_owner: HWND,
    h_instance: HANDLE,
    lpstr_filter: *const u16,
    lpstr_custom_filter: *mut u16,
    n_max_cust_filter: u32,
    n_filter_index: u32,
    lpstr_file: *mut u16,
    n_max_file: u32,
    lpstr_file_title: *mut u16,
    n_max_file_title: u32,
    lpstr_initial_dir: *const u16,
    lpstr_title: *const u16,
    flags: u32,
    n_file_offset: u16,
    n_file_extension: u16,
    lpstr_def_ext: *const u16,
    l_cust_data: LPARAM,
    lpfn_hook: *const c_void,
    lp_template_name: *const u16,
    pv_reserved: *mut c_void,
    dw_reserved: u32,
    flags_ex: u32,
}

/// 系统「打开文件」对话框；取消返回 None。
pub fn pick_file_dialog(owner: HWND) -> Option<String> {
    pick_file_dialog_with_filter(
        owner,
        "选择要添加到磁贴的文件",
        "程序 / 快捷方式 / 脚本\0*.exe;*.lnk;*.bat;*.cmd;*.ps1\0所有文件 (*.*)\0*.*\0\0",
    )
}

/// 系统「选择图片」对话框（用作存档同步的游戏封面）；取消返回 None。
pub fn pick_image_dialog(owner: HWND) -> Option<String> {
    pick_file_dialog_with_filter(
        owner,
        "选择游戏封面图片",
        "图片 (*.jpg;*.jpeg;*.png;*.bmp)\0*.jpg;*.jpeg;*.png;*.bmp\0所有文件 (*.*)\0*.*\0\0",
    )
}

/// 给系统文件对话框一个确定存在的初始目录。
/// 不能留空（lpstrInitialDir=NULL）：那样 Windows 会退回进程当前目录，一旦当前目录失效
/// （exe 从已被移动/删除的目录启动、自动更新后旧目录被清理等），带 OFN_PATHMUSTEXIST 的
/// 对话框会直接弹「路径不存在」并拒绝选择。这里按 图片→下载→exe 所在目录→数据目录→系统盘 兜底。
fn dialog_initial_dir() -> Option<Vec<u16>> {
    let known = |guid: KnownFolderGuid| -> Option<String> {
        let sh = dynamic_fn("shell32.dll", "SHGetKnownFolderPath").map(|p| p as usize)?;
        let free = dynamic_fn("ole32.dll", "CoTaskMemFree").map(|p| p as usize);
        let f: unsafe extern "system" fn(
            *const KnownFolderGuid,
            u32,
            HANDLE,
            *mut *mut u16,
        ) -> i32 = unsafe { std::mem::transmute(sh) };
        let mut ptr: *mut u16 = std::ptr::null_mut();
        let hr = unsafe { f(&guid, 0, std::ptr::null_mut(), &mut ptr) };
        let mut got = None;
        if hr >= 0 && !ptr.is_null() {
            let mut len = 0usize;
            unsafe {
                while *ptr.add(len) != 0 {
                    len += 1;
                    if len > 32768 {
                        break;
                    }
                }
            }
            if len > 0 {
                let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) });
                if !s.trim().is_empty() {
                    got = Some(s);
                }
            }
            if let Some(fr) = free {
                let ff: unsafe extern "system" fn(*mut c_void) = unsafe { std::mem::transmute(fr) };
                unsafe { ff(ptr as *mut c_void) };
            }
        }
        got
    };
    let g = |d1: u32, d2: u16, d3: u16, d4: [u8; 8]| KnownFolderGuid {
        data1: d1,
        data2: d2,
        data3: d3,
        data4: d4,
    };
    let mut cands: Vec<String> = Vec::new();
    if let Some(p) = known(g(0x33E28130, 0x4E1E, 0x4676, [0x83, 0x5A, 0x98, 0x39, 0x5C, 0x3B, 0xC3, 0xBB])) {
        cands.push(p); // Pictures
    }
    if let Some(p) = known(g(0x374DE290, 0x123F, 0x4565, [0x91, 0x64, 0x39, 0xC4, 0x92, 0x5E, 0x46, 0x7B])) {
        cands.push(p); // Downloads
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            cands.push(dir.to_string_lossy().into_owned());
        }
    }
    cands.push(crate::store::data_dir().to_string_lossy().into_owned());
    if let Ok(sd) = std::env::var("SystemDrive") {
        cands.push(format!("{}\\", sd));
    }
    for c in cands {
        let t = c.trim().trim_end_matches(['\\', '/']);
        if t.len() >= 2 && std::path::Path::new(t).is_dir() {
            return Some(wide(t));
        }
    }
    None
}

fn pick_file_dialog_with_filter(owner: HWND, title_text: &str, filter_text: &str) -> Option<String> {
    static FN: OnceLock<Option<usize>> = OnceLock::new();
    let f = FN.get_or_init(|| dynamic_fn("comdlg32.dll", "GetOpenFileNameW").map(|p| p as usize));
    let Some(p) = *f else { return None };
    let filter: Vec<u16> = filter_text.encode_utf16().collect();
    let title = wide(title_text);
    let initial_dir = dialog_initial_dir();
    let mut file_buf = vec![0u16; 32768];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.l_struct_size = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwnd_owner = owner;
    ofn.lpstr_filter = filter.as_ptr();
    ofn.n_filter_index = 1;
    ofn.lpstr_file = file_buf.as_mut_ptr();
    ofn.n_max_file = file_buf.len() as u32;
    ofn.lpstr_title = title.as_ptr();
    if let Some(dir) = &initial_dir {
        ofn.lpstr_initial_dir = dir.as_ptr();
    }
    // OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_EXPLORER
    ofn.flags = 0x0000_0008 | 0x0000_0800 | 0x0000_1000 | 0x0008_0000;
    let func: unsafe extern "system" fn(*mut OPENFILENAMEW) -> BOOL =
        unsafe { std::mem::transmute(p) };
    let ok = unsafe { func(&mut ofn) };
    if ok == 0 {
        return None;
    }
    let path = from_wide(&file_buf);
    if path.is_empty() {
        None
    } else {
        Some(path)
    }
}

#[repr(C)]
struct BROWSEINFOW {
    hwnd_owner: HWND,
    pidl_root: *const c_void,
    psz_display_name: *mut u16,
    lpsz_title: *const u16,
    ul_flags: u32,
    lpfn: Option<unsafe extern "system" fn(HWND, u32, LPARAM, LPARAM) -> i32>,
    l_param: LPARAM,
    i_image: i32,
}

/// 系统「选择文件夹」对话框；取消返回 None。
pub fn pick_folder_dialog(owner: HWND) -> Option<String> {
    static BROWSE: OnceLock<Option<usize>> = OnceLock::new();
    static GET_PATH: OnceLock<Option<usize>> = OnceLock::new();
    static FREE_PIDL: OnceLock<Option<usize>> = OnceLock::new();
    let browse = BROWSE.get_or_init(|| dynamic_fn("shell32.dll", "SHBrowseForFolderW").map(|p| p as usize));
    let get_path = GET_PATH.get_or_init(|| dynamic_fn("shell32.dll", "SHGetPathFromIDListW").map(|p| p as usize));
    let free_pidl = FREE_PIDL.get_or_init(|| dynamic_fn("ole32.dll", "CoTaskMemFree").map(|p| p as usize));
    let (Some(browse), Some(get_path)) = (*browse, *get_path) else {
        return None;
    };
    let title = wide("选择要添加到磁贴的文件夹");
    let mut display_buf = vec![0u16; 512];
    let mut bi = BROWSEINFOW {
        hwnd_owner: owner,
        pidl_root: std::ptr::null(),
        psz_display_name: display_buf.as_mut_ptr(),
        lpsz_title: title.as_ptr(),
        // BIF_RETURNONLYFSDIRS | BIF_EDITBOX：只返回文件系统目录，并允许直接输入路径
        ul_flags: 0x0001 | 0x0010,
        lpfn: None,
        l_param: 0,
        i_image: 0,
    };
    let browse_fn: unsafe extern "system" fn(*mut BROWSEINFOW) -> *mut c_void =
        unsafe { std::mem::transmute(browse) };
    let pidl = unsafe { browse_fn(&mut bi) };
    if pidl.is_null() {
        return None;
    }
    let mut path_buf = vec![0u16; 32768];
    let get_path_fn: unsafe extern "system" fn(*const c_void, *mut u16) -> BOOL =
        unsafe { std::mem::transmute(get_path) };
    let ok = unsafe { get_path_fn(pidl, path_buf.as_mut_ptr()) };
    if let Some(free) = *free_pidl {
        let free_fn: unsafe extern "system" fn(*mut c_void) = unsafe { std::mem::transmute(free) };
        unsafe { free_fn(pidl) };
    }
    if ok == 0 {
        return None;
    }
    let path = from_wide(&path_buf);
    if path.trim().is_empty() {
        None
    } else {
        Some(path)
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct KnownFolderGuid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// 用于存档路径自动匹配的系统已知文件夹：返回 (令牌标签, 本机路径)，按调用顺序（后续会按路径长度排序使用）。
/// 覆盖文档 / 保存的游戏 / AppData / 用户目录 / 桌面；失败时回退到对应环境变量。
pub fn known_save_roots() -> Vec<(&'static str, String)> {
    static CACHE: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let sh = dynamic_fn("shell32.dll", "SHGetKnownFolderPath").map(|p| p as usize);
            let free = dynamic_fn("ole32.dll", "CoTaskMemFree").map(|p| p as usize);
            let mut out: Vec<(&'static str, String)> = Vec::new();
            let mut add = |tag: &'static str, guid: KnownFolderGuid, fallback: Option<String>| {
                let mut got: Option<String> = None;
                if let Some(func) = sh {
                    let f: unsafe extern "system" fn(
                        *const KnownFolderGuid,
                        u32,
                        HANDLE,
                        *mut *mut u16,
                    ) -> i32 = unsafe { std::mem::transmute(func) };
                    let mut ptr: *mut u16 = std::ptr::null_mut();
                    let hr = unsafe { f(&guid, 0, std::ptr::null_mut(), &mut ptr) };
                    if hr >= 0 && !ptr.is_null() {
                        let mut len = 0usize;
                        unsafe {
                            while *ptr.add(len) != 0 {
                                len += 1;
                                if len > 32768 {
                                    break;
                                }
                            }
                        }
                        if len > 0 {
                            let s = String::from_utf16_lossy(unsafe {
                                std::slice::from_raw_parts(ptr, len)
                            });
                            if !s.trim().is_empty() {
                                got = Some(s);
                            }
                        }
                        if let Some(fr) = free {
                            let ff: unsafe extern "system" fn(*mut c_void) =
                                unsafe { std::mem::transmute(fr) };
                            unsafe { ff(ptr as *mut c_void) };
                        }
                    }
                }
                if got.is_none() {
                    got = fallback;
                }
                if let Some(mut p) = got {
                    while p.ends_with(['\\', '/']) && p.len() > 3 {
                        p.pop();
                    }
                    if !p.is_empty() && p.len() > 1 {
                        out.push((tag, p));
                    }
                }
            };
            let profile = std::env::var("USERPROFILE").ok();
            let appdata = std::env::var("APPDATA").ok();
            let localappdata = std::env::var("LOCALAPPDATA").ok();
            let sub = |base: &Option<String>, name: &str| -> Option<String> {
                base.as_ref()
                    .filter(|b| !b.trim().is_empty())
                    .map(|b| format!("{}\\{}", b.trim_end_matches(['\\', '/']), name))
            };
            let g = |d1: u32, d2: u16, d3: u16, d4: [u8; 8]| KnownFolderGuid {
                data1: d1,
                data2: d2,
                data3: d3,
                data4: d4,
            };
            add(
                "LOCALAPPDATA",
                g(0xF1B32785, 0x6FBA, 0x4FCF, [0x9D, 0x55, 0x7B, 0x8E, 0x7F, 0x15, 0x70, 0x91]),
                localappdata,
            );
            add(
                "APPDATA",
                g(0x3EB685DB, 0x65F9, 0x4CF6, [0xA0, 0x3A, 0xE3, 0xEF, 0x65, 0x72, 0x9F, 0x3D]),
                appdata,
            );
            add(
                "DOCUMENTS",
                g(0xFDD39AD0, 0x238F, 0x46AF, [0xAD, 0xB4, 0x6C, 0x85, 0x48, 0x03, 0x69, 0xC7]),
                sub(&profile, "Documents"),
            );
            add(
                "SAVEDGAMES",
                g(0x4C5C32FF, 0xBB9D, 0x43B0, [0xB5, 0xB4, 0x2D, 0x72, 0xE5, 0x4E, 0xAA, 0xA4]),
                sub(&profile, "Saved Games"),
            );
            add(
                "DESKTOP",
                g(0xB4BFCC3A, 0xDB2C, 0x424C, [0xB0, 0x29, 0x7F, 0xE9, 0x9A, 0x87, 0xC6, 0x41]),
                sub(&profile, "Desktop"),
            );
            add(
                "USERPROFILE",
                g(0x5E6C858F, 0x0E22, 0x4760, [0x9A, 0xFE, 0xEA, 0x33, 0x17, 0xB6, 0x71, 0x73]),
                profile,
            );
            out
        })
        .clone()
}

// ============================================================ 托盘图标 / 窗口样式（v4.1 掌机扩展模式）

pub const SW_SHOWNOACTIVATE: i32 = 4;
pub const HWND_TOPMOST: HWND = -1isize as HWND;
pub const SWP_NOSIZE: u32 = 0x0001;
pub const SWP_NOZORDER: u32 = 0x0004;
pub const SWP_NOMOVE: u32 = 0x0002;
pub const SWP_NOACTIVATE: u32 = 0x0010;
pub const SWP_FRAMECHANGED: u32 = 0x0020;
pub const SWP_SHOWWINDOW: u32 = 0x0040;
pub const SWP_NOOWNERZORDER: u32 = 0x0200;

pub const NIM_ADD: u32 = 0;
pub const NIM_MODIFY: u32 = 1;
pub const NIM_DELETE: u32 = 2;
pub const NIF_MESSAGE: u32 = 0x01;
pub const NIF_ICON: u32 = 0x02;
pub const NIF_TIP: u32 = 0x04;
pub const NIF_SHOWTIP: u32 = 0x80;
pub const MF_STRING: u32 = 0x0000;
pub const TPM_RIGHTBUTTON: u32 = 0x0002;
pub const TPM_BOTTOMALIGN: u32 = 0x0020;
pub const WM_COMMAND: u32 = 0x0111;
pub const WM_NULL: u32 = 0;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

#[repr(C)]
pub struct NOTIFYICONDATAW {
    pub cb_size: u32,
    pub hwnd: HWND,
    pub u_id: u32,
    pub u_flags: u32,
    pub u_callback_message: u32,
    pub h_icon: HANDLE,
    pub sz_tip: [u16; 128],
    pub dw_state: u32,
    pub dw_state_mask: u32,
    pub sz_info: [u16; 256],
    pub u_version: u32,
    pub sz_info_title: [u16; 64],
    pub dw_info_flags: u32,
    pub guid_item: GUID,
    pub h_balloon_icon: HANDLE,
}

impl Default for NOTIFYICONDATAW {
    fn default() -> Self {
        Self {
            cb_size: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hwnd: std::ptr::null_mut(),
            u_id: 0,
            u_flags: 0,
            u_callback_message: 0,
            h_icon: std::ptr::null_mut(),
            sz_tip: [0u16; 128],
            dw_state: 0,
            dw_state_mask: 0,
            sz_info: [0u16; 256],
            u_version: 0,
            sz_info_title: [0u16; 64],
            dw_info_flags: 0,
            guid_item: GUID::default(),
            h_balloon_icon: std::ptr::null_mut(),
        }
    }
}

#[link(name = "shell32")]
extern "system" {
    pub fn Shell_NotifyIconW(dw_message: u32, lp_data: *mut NOTIFYICONDATAW) -> BOOL;
}

#[link(name = "user32")]
extern "system" {
    pub fn CreateIconFromResourceEx(
        presbits: *const u8,
        dwressize: u32,
        ficon: BOOL,
        dwver: u32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> HANDLE;
    pub fn LoadIconW(hinstance: HANDLE, name: *const u16) -> HANDLE;
    pub fn CreatePopupMenu() -> HANDLE;
    pub fn AppendMenuW(hmenu: HANDLE, uflags: u32, uidnewitem: usize, lpnewitem: *const u16) -> BOOL;
    pub fn TrackPopupMenu(
        hmenu: HANDLE,
        uflags: u32,
        x: i32,
        y: i32,
        nreserved: i32,
        hwnd: HWND,
        prc: *const c_void,
    ) -> BOOL;
    pub fn DestroyMenu(hmenu: HANDLE) -> BOOL;
    pub fn GetCursorPos(lp: *mut POINT) -> BOOL;
    pub fn GetWindowLongPtrW(h: HWND, index: i32) -> isize;
    pub fn SetWindowLongPtrW(h: HWND, index: i32, new: isize) -> isize;
    pub fn SetWindowPos(
        h: HWND,
        insert_after: HWND,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> BOOL;
    pub fn FindWindowW(class: *const u16, title: *const u16) -> HWND;
    pub fn GetShellWindow() -> HWND;
}

/// 把 64×64 RGBA 像素打包成 RT_ICON 资源，CreateIconFromResourceEx 生成 HICON（供托盘图标使用）。
pub fn create_icon_from_rgba(rgba: &[u8], w: u32, h: u32) -> HANDLE {
    if rgba.len() < (w * h * 4) as usize {
        return std::ptr::null_mut();
    }
    let w = w as usize;
    let h = h as usize;
    let xor_size = w * h * 4;
    let mask_row = ((w + 31) / 32) * 4;
    let and_size = mask_row * h;
    let mut blob: Vec<u8> = Vec::with_capacity(40 + xor_size + and_size);
    // BITMAPINFOHEADER
    blob.extend_from_slice(&(40u32).to_le_bytes());
    blob.extend_from_slice(&(w as i32).to_le_bytes());
    blob.extend_from_slice(&((h * 2) as i32).to_le_bytes()); // XOR + AND
    blob.extend_from_slice(&(1u16).to_le_bytes()); // planes
    blob.extend_from_slice(&(32u16).to_le_bytes()); // bpp
    blob.extend_from_slice(&(0u32).to_le_bytes()); // BI_RGB
    blob.extend_from_slice(&((xor_size + and_size) as u32).to_le_bytes());
    for _ in 0..4 {
        blob.extend_from_slice(&0u32.to_le_bytes()); // 0,0,clrUsed,clrImportant
    }
    // XOR 像素：BGRA，自下而上
    for y in (0..h).rev() {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let (r, g, b, a) = (rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]);
            // 透明像素置 0，避免边缘黑晕
            if a == 0 {
                blob.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                blob.extend_from_slice(&[b, g, r, a]);
            }
        }
    }
    // AND 掩码全 0（透明度交给 alpha 通道）
    blob.resize(blob.len() + and_size, 0);
    unsafe {
        let hicon = CreateIconFromResourceEx(
            blob.as_ptr(),
            blob.len() as u32,
            1,
            0x0003_0000,
            w as i32,
            h as i32,
            0,
        );
        if !hicon.is_null() {
            return hicon;
        }
        // 兜底：系统默认应用程序图标
        LoadIconW(std::ptr::null_mut(), 32512usize as *const u16)
    }
}

pub fn find_window_by_title(title: &str) -> HWND {
    unsafe { FindWindowW(std::ptr::null(), wide(title).as_ptr()) }
}

/// 让窗口不进入 Alt+Tab：设置 WS_EX_TOOLWINDOW。
pub fn configure_tool_window(h: HWND) {
    if h.is_null() {
        return;
    }
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as i32;
        let new_ex = ex | WS_EX_TOOLWINDOW;
        if new_ex != ex {
            SetWindowLongPtrW(h, GWL_EXSTYLE, new_ex as isize);
            SetWindowPos(
                h,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

/// 临时给主窗口加 / 去掉 WS_EX_NOACTIVATE（启动提示动画期间不抢焦点，正式呼出面板前恢复）。
pub fn set_noactivate(h: HWND, on: bool) {
    if h.is_null() {
        return;
    }
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as i32;
        let bit = 0x0800_0000; // WS_EX_NOACTIVATE
        let new_ex = if on { ex | bit } else { ex & !bit };
        if new_ex != ex {
            SetWindowLongPtrW(h, GWL_EXSTYLE, new_ex as isize);
            SetWindowPos(
                h,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

/// 当前前台窗口句柄（0 表示无）。
pub fn foreground_window() -> isize {
    unsafe { GetForegroundWindow() as isize }
}

/// 把焦点还给之前的窗口（隐藏面板时）；失败则退回桌面 shell。
pub fn restore_foreground(prev: isize) {
    unsafe {
        let cur = GetForegroundWindow();
        let me = find_window_by_title("GameToolboxPanel");
        if cur != me && !cur.is_null() {
            // 前台已经不是我们，不用抢
            return;
        }
        let mut target = prev as HWND;
        if target.is_null() || target == me {
            target = GetShellWindow();
        }
        if !target.is_null() {
            SetForegroundWindow(target);
        }
    }
}

/// 强制把面板窗口带到前台并拿到键盘焦点（绕过 Windows 前台锁：手柄组合键不产生输入事件时也能激活）。
pub fn force_foreground(h: HWND) {
    if h.is_null() {
        return;
    }
    unsafe {
        let fg = GetForegroundWindow();
        let fg_tid = if fg.is_null() { 0 } else { GetWindowThreadProcessId(fg, std::ptr::null_mut()) };
        let me_tid = GetCurrentThreadId();
        let attached = fg_tid != 0 && fg_tid != me_tid && AttachThreadInput(me_tid, fg_tid, 1) != 0;
        BringWindowToTop(h);
        let _ = SetForegroundWindow(h);
        SetActiveWindow(h);
        if attached {
            AttachThreadInput(me_tid, fg_tid, 0);
        }
    }
}

pub const SPI_GETWORKAREA: u32 = 0x0030;
pub const HWND_NOTOPMOST: HWND = -2isize as HWND;
pub const NIF_INFO: u32 = 0x0000_0004;
pub const NIIF_INFO: u32 = 0x0000_0001;
pub const NIIF_NOSOUND: u32 = 0x0000_0010;
pub const NIN_SELECT: u32 = 0x0400;
pub const WM_DESTROY: u32 = 0x0002;

#[link(name = "user32")]
extern "system" {
    pub fn SystemParametersInfoW(
        action: u32,
        param: u32,
        pv_param: *mut c_void,
        win_ini: u32,
    ) -> BOOL;
    pub fn GetSystemMetrics(index: i32) -> i32;
    fn GetDC(hwnd: HWND) -> HANDLE;
    fn ReleaseDC(hwnd: HWND, hdc: HANDLE) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn GetDeviceCaps(hdc: HANDLE, index: i32) -> i32;
}

/// 当前系统逻辑处理器数量（任务管理器 CPU 百分比口径：全核合计为 100%）。
pub fn logical_processor_count() -> usize {
    unsafe { GetActiveProcessorCount(0xFFFF).max(1) as usize }
}

/// 当前主显示器刷新率（Hz）。取不到或异常时回退 60；限制在 30–360。
pub fn display_refresh_hz() -> u32 {
    unsafe {
        let hdc = GetDC(std::ptr::null_mut());
        if hdc.is_null() {
            return 60;
        }
        // VREFRESH = 116
        let hz = GetDeviceCaps(hdc, 116);
        ReleaseDC(std::ptr::null_mut(), hdc);
        // 部分显卡 / 息屏 / 远程桌面下 VREFRESH 会返回 0 或 1，按未知处理回退 60Hz
        if hz < 30 {
            60
        } else {
            (hz as u32).min(360)
        }
    }
}

// ---------------- WinINet HTTP（自动更新：读取清单 / 下载新版本） ----------------

#[link(name = "wininet")]
extern "system" {
    fn InternetOpenW(
        agent: *const u16,
        access_type: u32,
        proxy: *const u16,
        proxy_bypass: *const u16,
        flags: u32,
    ) -> HANDLE;
    fn InternetOpenUrlW(
        session: HANDLE,
        url: *const u16,
        headers: *const u16,
        headers_len: u32,
        flags: u32,
        context: usize,
    ) -> HANDLE;
    fn InternetReadFile(
        request: HANDLE,
        buffer: *mut c_void,
        bytes_to_read: u32,
        bytes_read: *mut u32,
    ) -> BOOL;
    fn InternetSetOptionW(handle: HANDLE, option: u32, buffer: *const c_void, buffer_len: u32) -> BOOL;
    fn HttpQueryInfoW(
        request: HANDLE,
        info_level: u32,
        buffer: *mut c_void,
        buffer_len: *mut u32,
        index: *mut u32,
    ) -> BOOL;
    fn InternetCloseHandle(handle: HANDLE) -> BOOL;
    fn InternetConnectW(
        session: HANDLE,
        server: *const u16,
        port: u16,
        user: *const u16,
        pass: *const u16,
        service: u32,
        flags: u32,
        context: usize,
    ) -> HANDLE;
    fn HttpOpenRequestW(
        connect: HANDLE,
        verb: *const u16,
        object: *const u16,
        version: *const u16,
        referrer: *const u16,
        accept_types: *const *const u16,
        flags: u32,
        context: usize,
    ) -> HANDLE;
    fn HttpSendRequestW(
        request: HANDLE,
        headers: *const u16,
        headers_len: u32,
        optional: *const c_void,
        optional_len: u32,
    ) -> BOOL;
}

const INTERNET_OPTION_CONNECT_TIMEOUT: u32 = 2;
const INTERNET_OPTION_SEND_TIMEOUT: u32 = 5;
const INTERNET_OPTION_RECEIVE_TIMEOUT: u32 = 6;
const INTERNET_FLAG_RELOAD: u32 = 0x8000_0000;
const INTERNET_FLAG_NO_CACHE_WRITE: u32 = 0x0400_0000;
const INTERNET_FLAG_NO_UI: u32 = 0x0000_0200;
const INTERNET_FLAG_KEEP_CONNECTION: u32 = 0x0040_0000;
const INTERNET_FLAG_SECURE: u32 = 0x0080_0000;

fn set_inet_timeouts(handle: HANDLE, ms: u32) {
    if handle.is_null() {
        return;
    }
    let v = ms;
    unsafe {
        for opt in [
            INTERNET_OPTION_CONNECT_TIMEOUT,
            INTERNET_OPTION_SEND_TIMEOUT,
            INTERNET_OPTION_RECEIVE_TIMEOUT,
        ] {
            let _ = InternetSetOptionW(
                handle,
                opt,
                &v as *const u32 as *const c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }
}

fn http_get_stream(
    url: &str,
    max_bytes: u64,
    timeout_ms: u32,
    mut sink: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<u64, String> {
    unsafe {
        let session = InternetOpenW(
            wide("GameToolbox").as_ptr(),
            0, // INTERNET_OPEN_TYPE_PRECONFIG：沿用系统代理设置
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        if session.is_null() {
            return Err(format!("网络初始化失败（Win32={}）", GetLastError()));
        }
        set_inet_timeouts(session, timeout_ms);
        let request = InternetOpenUrlW(
            session,
            wide(url).as_ptr(),
            std::ptr::null(),
            0,
            INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE,
            0,
        );
        if request.is_null() {
            let e = GetLastError();
            InternetCloseHandle(session);
            return Err(format!("连接失败（Win32={}）", e));
        }
        set_inet_timeouts(request, timeout_ms);
        let result = (|| -> Result<u64, String> {
            // HTTP_QUERY_STATUS_CODE = 19，HTTP_QUERY_FLAG_NUMBER = 0x2000_0000
            let mut status: u32 = 0;
            let mut slen = std::mem::size_of::<u32>() as u32;
            let q = HttpQueryInfoW(
                request,
                19 | 0x2000_0000,
                &mut status as *mut u32 as *mut c_void,
                &mut slen,
                std::ptr::null_mut(),
            );
            if q != 0 && status != 200 {
                return Err(format!("HTTP {}", status));
            }
            let mut total: u64 = 0;
            let mut buf = [0u8; 16 * 1024];
            loop {
                let mut read: u32 = 0;
                let ok = InternetReadFile(
                    request,
                    buf.as_mut_ptr() as *mut c_void,
                    buf.len() as u32,
                    &mut read,
                );
                if ok == 0 {
                    return Err(format!("读取失败（Win32={}）", GetLastError()));
                }
                if read == 0 {
                    break;
                }
                let chunk = &buf[..read as usize];
                total = total.saturating_add(read as u64);
                if total > max_bytes {
                    return Err("内容过大".to_string());
                }
                sink(chunk)?;
            }
            Ok(total)
        })();
        InternetCloseHandle(request);
        InternetCloseHandle(session);
        result
    }
}

/// 下载小文本 / JSON（自动更新清单）。
pub fn http_get_bytes(url: &str, max_bytes: usize, timeout_ms: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    http_get_stream(url, max_bytes as u64, timeout_ms, |chunk| {
        out.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(out)
}

/// 下载文件到 path（先写调用方指定的临时文件），返回字节数。
pub fn http_download_file(
    url: &str,
    path: &str,
    max_bytes: u64,
    timeout_ms: u32,
) -> Result<u64, String> {
    http_download_file_progress(url, path, max_bytes, timeout_ms, |_| {})
}

/// 带下载进度回调的文件下载：每写入一块调用 on_progress(已下载字节数)。
pub fn http_download_file_progress(
    url: &str,
    path: &str,
    max_bytes: u64,
    timeout_ms: u32,
    mut on_progress: impl FnMut(u64),
) -> Result<u64, String> {
    let mut file = std::fs::File::create(path).map_err(|e| format!("写入失败：{}", e))?;
    let mut downloaded = 0u64;
    let res = http_get_stream(url, max_bytes, timeout_ms, |chunk| {
        use std::io::Write;
        file.write_all(chunk).map_err(|e| format!("写入失败：{}", e))?;
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        on_progress(downloaded);
        Ok(())
    });
    if res.is_err() {
        drop(file);
        let _ = std::fs::remove_file(path);
    }
    res
}

/// 主显示器工作区（物理像素，已排除任务栏；启动动画用）。
pub fn work_area() -> RECT {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe {
        let ok = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            &mut r as *mut RECT as *mut c_void,
            0,
        );
        if ok == 0 || r.right <= r.left || r.bottom <= r.top {
            r = full_screen_rect();
        }
    }
    r
}

/// 主显示器完整区域（物理像素，包含底部任务栏）：面板贴右侧 100% 高并置顶时覆盖任务栏。
#[repr(C)]
#[derive(Clone, Copy)]
struct MONITORINFOEXW {
    cb_size: u32,
    rc_monitor: RECT,
    rc_work: RECT,
    dw_flags: u32,
    sz_device: [u16; 32],
}

#[derive(Clone, Debug)]
pub struct DisplayInfo {
    /// 设备名（如 \\.\DISPLAY1），用于持久化选择，插拔 / 改主屏后仍尽量匹配。
    pub device: String,
    /// 界面展示文本（如「主屏 · 1920×1080」）。
    pub label: String,
    pub rect: RECT,
    pub primary: bool,
    pub width: i32,
    pub height: i32,
}

/// 枚举所有显示器：主屏排第一，其余按从左到右、从上到下排序。
pub fn list_displays() -> Vec<DisplayInfo> {
    let mut out: Vec<DisplayInfo> = Vec::new();
    unsafe extern "system" fn cb(mon: HANDLE, _hdc: HANDLE, _clip: *mut RECT, lp: LPARAM) -> BOOL {
        unsafe {
            let out = &mut *(lp as *mut Vec<DisplayInfo>);
            let mut mi: MONITORINFOEXW = std::mem::zeroed();
            mi.cb_size = std::mem::size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(mon, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO) != 0 {
                let device = from_wide(&mi.sz_device);
                let width = (mi.rc_monitor.right - mi.rc_monitor.left).max(1);
                let height = (mi.rc_monitor.bottom - mi.rc_monitor.top).max(1);
                out.push(DisplayInfo {
                    label: String::new(),
                    device,
                    rect: mi.rc_monitor,
                    primary: (mi.dw_flags & 1) != 0,
                    width,
                    height,
                });
            }
        }
        1
    }
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(cb),
            &mut out as *mut Vec<DisplayInfo> as LPARAM,
        );
    }
    out.sort_by(|a, b| {
        b.primary
            .cmp(&a.primary)
            .then_with(|| a.rect.left.cmp(&b.rect.left))
            .then_with(|| a.rect.top.cmp(&b.rect.top))
    });
    for (i, d) in out.iter_mut().enumerate() {
        d.label = if d.primary {
            format!("主屏 · {}×{}", d.width, d.height)
        } else {
            format!("显示器 {} · {}×{}", i + 1, d.width, d.height)
        };
    }
    out
}

/// 指定设备（为空 / 未找到时用主屏）的完整屏幕区域（含任务栏）。
pub fn full_screen_rect_for(device: &str) -> RECT {
    let displays = list_displays();
    if !device.trim().is_empty() {
        if let Some(d) = displays
            .iter()
            .find(|d| d.device.eq_ignore_ascii_case(device.trim()))
        {
            return d.rect;
        }
    }
    if let Some(p) = displays.iter().find(|d| d.primary) {
        return p.rect;
    }
    full_screen_rect()
}

pub fn full_screen_rect() -> RECT {
    unsafe {
        RECT {
            left: 0,
            top: 0,
            right: GetSystemMetrics(0).max(1),
            bottom: GetSystemMetrics(1).max(1),
        }
    }
}

/// 把面板窗口贴到指定物理像素位置并置顶显示；activate=true 时把键盘焦点给面板。
pub fn show_panel_window(h: HWND, x: i32, y: i32, w: i32, hgt: i32, activate: bool) {
    if h.is_null() {
        return;
    }
    unsafe {
        let flags = SWP_SHOWWINDOW | if activate { 0 } else { SWP_NOACTIVATE };
        SetWindowPos(h, HWND_TOPMOST, x, y, w, hgt, flags | SWP_NOOWNERZORDER);
        if activate {
            force_foreground(h);
        }
    }
}

/// 滑动动画期间只移动窗口位置（不改尺寸 / 不改变置顶带顺序 / 不抢焦点）。
pub fn move_panel_window(h: HWND, x: i32, y: i32) {
    if h.is_null() {
        return;
    }
    unsafe {
        SetWindowPos(
            h,
            std::ptr::null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// 隐藏面板到屏幕外（取消置顶）。
pub fn hide_panel_window(h: HWND, keep_w: i32, keep_h: i32) {
    if h.is_null() {
        return;
    }
    unsafe {
        SetWindowPos(
            h,
            HWND_NOTOPMOST,
            -32000,
            -32000,
            keep_w,
            keep_h,
            SWP_NOACTIVATE,
        );
    }
}

/// 重新把面板压到置顶带最上层（不移动、不抢焦点）：盖住任务栏等其它置顶窗口。
pub fn assert_topmost(h: HWND) {
    if h.is_null() {
        return;
    }
    unsafe {
        SetWindowPos(
            h,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}


// ---------------- CPU 亲和性（无驱动限制游戏使用的物理核心） ----------------

#[link(name = "kernel32")]
extern "system" {
    fn GetProcessAffinityMask(
        h_process: HANDLE,
        process_mask: *mut usize,
        system_mask: *mut usize,
    ) -> BOOL;
    fn SetProcessAffinityMask(h_process: HANDLE, process_mask: usize) -> BOOL;
    fn SetThreadAffinityMask(h_thread: HANDLE, thread_mask: usize) -> usize;
    fn GetLogicalProcessorInformationEx(
        relationship_type: u32,
        buffer: *mut c_void,
        returned_length: *mut u32,
    ) -> BOOL;
}

/// 实时查询当前系统的物理核列表（每个物理核返回其包含的 SMT 逻辑处理器掩码集合）。
/// 不依赖 WMI / 驱动；遍历 `RelationProcessorCore` 的所有处理器组记录，单处理器组
/// （Win 掌机均在 group 0）内最多 64 个逻辑处理器。调用方可在运行期重复调用以感知拓扑变化。
pub fn physical_core_masks() -> Vec<u64> {
    const RELATION_PROCESSOR_CORE: u32 = 0;
    let mut masks: Vec<u64> = Vec::new();
    unsafe {
        let mut len: u32 = 0;
        let _ = GetLogicalProcessorInformationEx(
            RELATION_PROCESSOR_CORE,
            std::ptr::null_mut(),
            &mut len,
        );
        if len >= 8 && len < 4 * 1024 * 1024 {
            let mut buf = vec![0u8; len as usize];
            if GetLogicalProcessorInformationEx(
                RELATION_PROCESSOR_CORE,
                buf.as_mut_ptr() as *mut c_void,
                &mut len,
            ) != 0
            {
                let mask_bytes = std::mem::size_of::<usize>();
                // GROUP_AFFINITY = Mask(usize) + Group(u16) + Reserved[3](6 bytes)，按 usize 对齐。
                let ga_stride = mask_bytes + 8;
                let mut off = 0usize;
                while off + 8 <= buf.len() {
                    let size = u32::from_le_bytes([
                        buf[off + 4],
                        buf[off + 5],
                        buf[off + 6],
                        buf[off + 7],
                    ]) as usize;
                    if size < 8 || off + size > buf.len() {
                        break;
                    }
                    // SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX:
                    //   Relationship(4) + Size(4) + PROCESSOR_RELATIONSHIP:
                    //   Flags(1) + EfficiencyClass(1) + Reserved[20] + GroupCount(2)
                    //   + GROUP_AFFINITY GroupMask[GroupCount]（相对记录头 +32 开始）
                    if size >= 32 + ga_stride && off + 32 + ga_stride <= buf.len() {
                        let group_count =
                            u16::from_le_bytes([buf[off + 30], buf[off + 31]]) as usize;
                        for gi in 0..group_count.min(64) {
                            let ga = off + 32 + gi * ga_stride;
                            if ga + ga_stride > off + size || ga + mask_bytes + 2 > buf.len() {
                                break;
                            }
                            let mut bytes = [0u8; 8];
                            bytes[..mask_bytes].copy_from_slice(&buf[ga..ga + mask_bytes]);
                            let mask = usize::from_le_bytes(bytes) as u64;
                            let group =
                                u16::from_le_bytes([buf[ga + mask_bytes], buf[ga + mask_bytes + 1]]);
                            // 旧式进程亲和性 API 只作用于 group 0；掌机与常规桌面均为单组。
                            if mask != 0 && group == 0 {
                                masks.push(mask);
                                break;
                            }
                        }
                    }
                    off += size;
                }
            }
        }
        if masks.is_empty() {
            // 兜底：用系统可见的处理器掩码把每个逻辑处理器当成独立核心
            let h = GetCurrentProcess();
            let mut pm: usize = 0;
            let mut sm: usize = 0;
            if GetProcessAffinityMask(h, &mut pm, &mut sm) != 0 {
                let bits = sm as u64;
                for b in 0..64u32 {
                    if bits & (1u64 << b) != 0 {
                        masks.push(1u64 << b);
                    }
                }
            }
        }
    }
    masks.sort_unstable();
    masks.dedup();
    masks.sort_unstable_by_key(|m| (m.trailing_zeros(), *m));
    masks
}

pub fn get_process_affinity(pid: u32) -> Option<usize> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(
            PROCESS_QUERY_INFORMATION | PROCESS_SET_INFORMATION,
            0,
            pid,
        );
        if h.is_null() {
            return None;
        }
        let mut pm: usize = 0;
        let mut sm: usize = 0;
        let ok = GetProcessAffinityMask(h, &mut pm, &mut sm);
        CloseHandle(h);
        if ok != 0 { Some(pm) } else { None }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcessorPowerInformation {
    number: u32,
    max_mhz: u32,
    current_mhz: u32,
    mhz_limit: u32,
    max_idle_state: u32,
    current_idle_state: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CpuPowerSnapshot {
    pub logical: usize,
    pub avg_current_mhz: u32,
    pub max_current_mhz: u32,
    pub max_limit_mhz: u32,
    pub max_clock_mhz: u32,
}

/// 读取 Windows 电源管理器当前各逻辑处理器的实时频率与当前生效频率上限（NtPowerInformation ProcessorInformation）。
pub fn cpu_power_info() -> Option<CpuPowerSnapshot> {
    unsafe {
        let mut n = GetActiveProcessorCount(0xFFFF) as usize;
        if n == 0 || n > 512 {
            n = 64;
        }
        let mut buf = vec![ProcessorPowerInformation::default(); n];
        let bytes = (n * std::mem::size_of::<ProcessorPowerInformation>()) as u32;
        let st = NtPowerInformation(
            11, // ProcessorInformation
            std::ptr::null_mut(),
            0,
            buf.as_mut_ptr() as *mut c_void,
            bytes,
        );
        if st < 0 {
            return None;
        }
        let mut sum: u64 = 0;
        let mut max_cur = 0u32;
        let mut max_lim = 0u32;
        let mut max_clk = 0u32;
        let mut got = 0usize;
        for p in &buf {
            if p.max_mhz == 0 && p.current_mhz == 0 && p.mhz_limit == 0 {
                continue;
            }
            got += 1;
            sum += p.current_mhz as u64;
            max_cur = max_cur.max(p.current_mhz);
            max_lim = max_lim.max(p.mhz_limit);
            max_clk = max_clk.max(p.max_mhz);
        }
        if got == 0 {
            return None;
        }
        Some(CpuPowerSnapshot {
            logical: got,
            avg_current_mhz: (sum / got as u64) as u32,
            max_current_mhz: max_cur,
            max_limit_mhz: max_lim,
            max_clock_mhz: max_clk,
        })
    }
}

/// 把进程里所有已存在线程的亲和性一并改掉（游戏引擎常会给渲染/工作线程单独设亲和性，覆盖进程级掩码）。
/// 返回成功设置的线程数；失败的线程（正在退出等）直接忽略。
pub fn set_process_affinity_all_threads(pid: u32, mask: usize) -> Result<usize, String> {
    if pid == 0 || mask == 0 {
        return Err("无效的进程或亲和性掩码".into());
    }
    unsafe {
        let h = OpenProcess(
            PROCESS_QUERY_INFORMATION | PROCESS_SET_INFORMATION,
            0,
            pid,
        );
        if h.is_null() {
            let e = GetLastError();
            return Err(format!(
                "无法打开进程（Win32={}）{}",
                e,
                if e == 5 { "，请以管理员身份运行工具箱" } else { "" }
            ));
        }
        let ok = SetProcessAffinityMask(h, mask);
        let err = if ok == 0 { Some(GetLastError()) } else { None };
        CloseHandle(h);
        if let Some(e) = err {
            return Err(format!("设置核心亲和性失败（Win32={}）", e));
        }
        let mut done = 0usize;
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap != INVALID_HANDLE_VALUE {
            let mut e = THREADENTRY32::default();
            if Thread32First(snap, &mut e) != 0 {
                loop {
                    if e.th32_owner_process_id == pid {
                        let th = OpenThread(0x0020 | 0x0040, 0, e.th32_thread_id); // THREAD_SET_INFORMATION | THREAD_QUERY_INFORMATION
                        if !th.is_null() {
                            if SetThreadAffinityMask(th, mask) != 0 {
                                done += 1;
                            }
                            CloseHandle(th);
                        }
                    }
                    if Thread32Next(snap, &mut e) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
        Ok(done)
    }
}

// ------------------------------------------------------------ 电源模式 Overlay（Win11 电源模式滑块）
// 奥创等程序会把电源模式滑块切到「最佳性能」，对应的隐藏 overlay 方案会覆盖基础电源方案里的
// PROCFREQMAX / PROCTHROTTLEMAX，导致限频完全不生效。限频期间需要把 overlay 清回「平衡」，
// 结束时再恢复用户原来的电源模式。优先用文档化的 PowerSetUserConfiguredAC/DC PowerMode，
// 旧系统退回 powrprof 的 PowerSetActiveOverlayScheme。

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SystemPowerStatus {
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    system_status_flag: u8,
    battery_life_time: u32,
    battery_full_life_time: u32,
}

fn system_on_ac() -> bool {
    unsafe {
        let mut st = SystemPowerStatus::default();
        GetSystemPowerStatus(&mut st) != 0 && st.ac_line_status == 1
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PowerGuid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

fn parse_power_guid(s: &str) -> Option<PowerGuid> {
    let h: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if h.len() != 32 {
        return None;
    }
    let data1 = u32::from_str_radix(&h[0..8], 16).ok()?;
    let data2 = u16::from_str_radix(&h[8..12], 16).ok()?;
    let data3 = u16::from_str_radix(&h[12..16], 16).ok()?;
    let mut data4 = [0u8; 8];
    for i in 0..8 {
        data4[i] = u8::from_str_radix(&h[16 + i * 2..18 + i * 2], 16).ok()?;
    }
    Some(PowerGuid { data1, data2, data3, data4 })
}

fn normalize_guid(s: &str) -> String {
    s.trim().trim_matches(|c| c == '{' || c == '}').to_ascii_lowercase()
}

/// 当前注册表记录的 AC / DC 电源模式 overlay GUID；空字符串表示「平衡 / 无 overlay」。
pub fn current_power_overlay() -> String {
    let (ac, dc) = active_power_overlays();
    if system_on_ac() { ac } else { dc }
}

pub fn active_power_overlays() -> (String, String) {
    let key = "SYSTEM\\CurrentControlSet\\Control\\Power\\User\\PowerSchemes";
    let one = |name: &str| -> String {
        match reg_read_hklm(key, name) {
            Some(v) => {
                let g = normalize_guid(&v);
                if g.is_empty() || g.chars().all(|c| c == '0' || c == '-') {
                    String::new()
                } else {
                    g
                }
            }
            None => String::new(),
        }
    };
    (one("ActiveOverlayAcPowerScheme"), one("ActiveOverlayDcPowerScheme"))
}

/// 当前系统活动的基础电源方案 GUID（注册表读取，低成本，用于每秒自检是否被奥创等切走）。
pub fn active_power_scheme_guid() -> Option<String> {
    let key = "SYSTEM\\CurrentControlSet\\Control\\Power\\User\\PowerSchemes";
    reg_read_hklm(key, "ActivePowerScheme").and_then(|s| {
        let g = normalize_guid(&s);
        if g.is_empty() { None } else { Some(g) }
    })
}

fn set_overlay_single(guid: &str) -> bool {
    let g = if guid.is_empty() { PowerGuid::default() } else { match parse_power_guid(guid) { Some(g) => g, None => return false } };
    unsafe {
        let Some(p) = dynamic_fn("powrprof.dll", "PowerSetActiveOverlayScheme") else {
            return false;
        };
        let f: unsafe extern "system" fn(PowerGuid) -> u32 = std::mem::transmute(p);
        f(g) == 0
    }
}

/// 把 AC / DC 电源模式 overlay 都清为「平衡」（0 GUID），让基础电源方案的限频设置生效。
pub fn clear_power_overlays() {
    unsafe {
        let zero = PowerGuid::default();
        let mut done_any = false;
        let fac = dynamic_fn("powrprof.dll", "PowerSetUserConfiguredACPowerMode");
        if let Some(p) = fac {
            let f: unsafe extern "system" fn(*const PowerGuid) -> u32 = std::mem::transmute(p);
            if f(&zero) == 0 {
                done_any = true;
            }
        }
        let fdc = dynamic_fn("powrprof.dll", "PowerSetUserConfiguredDCPowerMode");
        if let Some(p) = fdc {
            let f: unsafe extern "system" fn(*const PowerGuid) -> u32 = std::mem::transmute(p);
            if f(&zero) == 0 {
                done_any = true;
            }
        }
        // 旧版系统没有上述按 AC/DC 区分的接口，或者调用后仍有 overlay：用旧接口再清一次。
        let cur = current_power_overlay();
        if !done_any || !cur.is_empty() {
            let _ = set_overlay_single("");
        }
    }
}

/// 还原用户原来的 AC / DC 电源模式 overlay（空字符串 = 平衡）。
pub fn restore_power_overlays(ac: &str, dc: &str) {
    unsafe {
        let parse = |s: &str| -> PowerGuid {
            if s.is_empty() { PowerGuid::default() } else { parse_power_guid(s).unwrap_or_default() }
        };
        let mut done_ac = false;
        let mut done_dc = false;
        let gac = parse(ac);
        let gdc = parse(dc);
        if let Some(p) = dynamic_fn("powrprof.dll", "PowerSetUserConfiguredACPowerMode") {
            let f: unsafe extern "system" fn(*const PowerGuid) -> u32 = std::mem::transmute(p);
            done_ac = f(&gac) == 0;
        }
        if let Some(p) = dynamic_fn("powrprof.dll", "PowerSetUserConfiguredDCPowerMode") {
            let f: unsafe extern "system" fn(*const PowerGuid) -> u32 = std::mem::transmute(p);
            done_dc = f(&gdc) == 0;
        }
        let expected = if system_on_ac() { ac } else { dc };
        let actual = current_power_overlay();
        if actual != expected {
            // 文档化接口没落到当前 overlay（或系统只有旧接口）：再用旧接口恢复/补一次
            let _ = set_overlay_single(expected);
        }
        let _ = (done_ac, done_dc);
    }
}

pub fn set_process_affinity(pid: u32, mask: usize) -> Result<(), String> {
    if pid == 0 || mask == 0 {
        return Err("无效的进程或亲和性掩码".into());
    }
    unsafe {
        let h = OpenProcess(
            PROCESS_QUERY_INFORMATION | PROCESS_SET_INFORMATION,
            0,
            pid,
        );
        if h.is_null() {
            let e = GetLastError();
            return Err(format!(
                "无法打开进程（Win32={}）{}",
                e,
                if e == 5 { "，请以管理员身份运行工具箱" } else { "" }
            ));
        }
        let ok = SetProcessAffinityMask(h, mask);
        let err = if ok == 0 { Some(GetLastError()) } else { None };
        CloseHandle(h);
        match err {
            None => Ok(()),
            Some(e) => Err(format!("设置核心亲和性失败（Win32={}）", e)),
        }
    }
}

/// 通用 WinINet HTTP 请求（支持 GET / POST，http / https，沿用系统代理）。
/// 返回 (HTTP 状态码, 响应体)；非 2xx 也会返回响应体方便读取接口错误信息。
fn http_request(
    method: &str,
    url: &str,
    headers: &str,
    body: Option<&[u8]>,
    max_bytes: usize,
    timeout_ms: u32,
) -> Result<(u32, Vec<u8>), String> {
    let (https, host, port, path) = parse_http_url(url)?;
    unsafe {
        let session = InternetOpenW(
            wide("GameToolbox").as_ptr(),
            0, // INTERNET_OPEN_TYPE_PRECONFIG
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        if session.is_null() {
            return Err(format!("网络初始化失败（Win32={}）", GetLastError()));
        }
        set_inet_timeouts(session, timeout_ms);
        let connect = InternetConnectW(
            session,
            wide(&host).as_ptr(),
            port,
            std::ptr::null(),
            std::ptr::null(),
            3, // INTERNET_SERVICE_HTTP
            if https { INTERNET_FLAG_SECURE } else { 0 },
            0,
        );
        if connect.is_null() {
            let e = GetLastError();
            InternetCloseHandle(session);
            return Err(format!("连接服务器失败（Win32={}）", e));
        }
        set_inet_timeouts(connect, timeout_ms);
        let flags = INTERNET_FLAG_RELOAD
            | INTERNET_FLAG_NO_CACHE_WRITE
            | INTERNET_FLAG_NO_UI // 失败不弹系统对话框
            | INTERNET_FLAG_KEEP_CONNECTION
            | if https { INTERNET_FLAG_SECURE } else { 0 };
        let req = HttpOpenRequestW(
            connect,
            wide(method).as_ptr(),
            wide(&path).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
            0,
        );
        if req.is_null() {
            let e = GetLastError();
            InternetCloseHandle(connect);
            InternetCloseHandle(session);
            return Err(format!("创建请求失败（Win32={}）", e));
        }
        set_inet_timeouts(req, timeout_ms);
        // WinINet 不会为手工拼头的 POST / PUT 自动补全 Content-Length，缺失时部分服务器会挂起或 411。
        let body_len = body.map(|b| b.len()).unwrap_or(0);
        let mut headers_final = headers.to_string();
        if body.is_some()
            && !headers_final
                .to_ascii_lowercase()
                .contains("content-length:")
        {
            headers_final.push_str(&format!("Content-Length: {}\r\n", body_len));
        }
        let headers = headers_final.trim();
        let hdr_w = if headers.is_empty() {
            None
        } else {
            Some(wide(headers))
        };
        let (bptr, blen) = match body {
            Some(b) => (b.as_ptr() as *const c_void, b.len() as u32),
            None => (std::ptr::null(), 0),
        };
        let ok = HttpSendRequestW(
            req,
            hdr_w.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null()),
            hdr_w.as_ref().map(|v| (v.len() - 1) as u32).unwrap_or(0),
            bptr,
            blen,
        );
        if ok == 0 {
            let e = GetLastError();
            InternetCloseHandle(req);
            InternetCloseHandle(connect);
            InternetCloseHandle(session);
            return Err(format!("发送请求失败（Win32={}）", e));
        }
        let mut status: u32 = 0;
        let mut slen = std::mem::size_of::<u32>() as u32;
        let _ = HttpQueryInfoW(
            req,
            19 | 0x2000_0000, // HTTP_QUERY_STATUS_CODE | HTTP_QUERY_FLAG_NUMBER
            &mut status as *mut u32 as *mut c_void,
            &mut slen,
            std::ptr::null_mut(),
        );
        let mut out = Vec::new();
        let mut buf = [0u8; 16 * 1024];
        loop {
            let mut read: u32 = 0;
            let r = InternetReadFile(
                req,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
                &mut read,
            );
            if r == 0 {
                let e = GetLastError();
                InternetCloseHandle(req);
                InternetCloseHandle(connect);
                InternetCloseHandle(session);
                return Err(format!("读取响应失败（Win32={}）", e));
            }
            if read == 0 {
                break;
            }
            if out.len() + read as usize > max_bytes {
                InternetCloseHandle(req);
                InternetCloseHandle(connect);
                InternetCloseHandle(session);
                return Err("响应内容过大".into());
            }
            out.extend_from_slice(&buf[..read as usize]);
        }
        InternetCloseHandle(req);
        InternetCloseHandle(connect);
        InternetCloseHandle(session);
        Ok((status, out))
    }
}

fn parse_http_url(url: &str) -> Result<(bool, String, u16, String), String> {
    let u = url.trim();
    let (scheme, rest) = u
        .split_once("://")
        .ok_or_else(|| "请求地址格式无效（需要 http:// 或 https://）".to_string())?;
    let https = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        _ => return Err("仅支持 http / https 地址".into()),
    };
    let (host_port, path) = match rest.split_once('/') {
        Some((h, p)) => (h, format!("/{}", p)),
        None => (rest, "/".to_string()),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => {
            let port = p.parse::<u16>().map_err(|_| "端口无效".to_string())?;
            (h.to_string(), port)
        }
        _ => (
            host_port.to_string(),
            if https { 443 } else { 80 },
        ),
    };
    if host.is_empty() {
        return Err("请求地址缺少主机名".into());
    }
    Ok((https, host, port, path))
}

/// POST JSON（OpenAI 兼容接口等）。返回 (HTTP 状态码, 响应体)。
pub fn http_post_json(
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    max_bytes: usize,
    timeout_ms: u32,
) -> Result<(u32, Vec<u8>), String> {
    let mut h = String::new();
    for (k, v) in headers {
        if k.contains(['\r', '\n']) || v.contains(['\r', '\n']) {
            return Err("请求头无效".into());
        }
        h.push_str(k);
        h.push_str(": ");
        h.push_str(v);
        h.push_str("\r\n");
    }
    http_request("POST", url, &h, Some(body), max_bytes, timeout_ms)
}

/// 带自定义请求头的 GET 文本（网页检索等）。
pub fn http_get_text_with_headers(
    url: &str,
    headers: &[(&str, &str)],
    max_bytes: usize,
    timeout_ms: u32,
) -> Result<(u32, Vec<u8>), String> {
    let mut h = String::new();
    for (k, v) in headers {
        h.push_str(k);
        h.push_str(": ");
        h.push_str(v);
        h.push_str("\r\n");
    }
    http_request("GET", url, &h, None, max_bytes, timeout_ms)
}

/// 通用原始 HTTP 请求（支持任意方法：PROPFIND / MKCOL / PUT / DELETE 等 WebDAV 动词）。
/// 返回 (HTTP 状态码, 响应体)；调用方负责检查状态码。请求头每行用 `Name: Value\r\n` 分隔。
pub fn http_request_raw(
    method: &str,
    url: &str,
    headers: &str,
    body: Option<&[u8]>,
    max_bytes: usize,
    timeout_ms: u32,
) -> Result<(u32, Vec<u8>), String> {
    for line in headers.lines() {
        if line.contains('\r') || line.contains('\n') || !line.contains(':') {
            return Err("请求头格式无效".into());
        }
    }
    http_request(method, url, headers, body, max_bytes, timeout_ms)
}

/// 带自定义请求头的流式 GET 下载到本机文件（WebDAV 云存档用）。
/// 仅 2xx 写入 `dest_path`，非 2xx 不创建文件并返回最多 8KB 响应体用于错误提示。
/// 返回 (HTTP 状态码, 已写入字节数, 非 2xx 时的响应体片段)。
pub fn http_download_with_headers(
    url: &str,
    headers: &str,
    dest_path: &str,
    max_bytes: u64,
    timeout_ms: u32,
) -> Result<(u32, u64, Vec<u8>), String> {
    http_download_with_headers_progress(url, headers, dest_path, max_bytes, timeout_ms, |_| {})
}

/// 同 `http_download_with_headers`，但每写入一块数据回调一次「已下载字节数」。
pub fn http_download_with_headers_progress(
    url: &str,
    headers: &str,
    dest_path: &str,
    max_bytes: u64,
    timeout_ms: u32,
    mut on_progress: impl FnMut(u64),
) -> Result<(u32, u64, Vec<u8>), String> {
    for line in headers.lines() {
        if line.contains('\r') || line.contains('\n') || !line.contains(':') {
            return Err("请求头格式无效".into());
        }
    }
    let (https, host, port, path) = parse_http_url(url)?;
    unsafe {
        let session = InternetOpenW(
            wide("GameToolbox").as_ptr(),
            0,
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        if session.is_null() {
            return Err(format!("网络初始化失败（Win32={}）", GetLastError()));
        }
        set_inet_timeouts(session, timeout_ms);
        let connect = InternetConnectW(
            session,
            wide(&host).as_ptr(),
            port,
            std::ptr::null(),
            std::ptr::null(),
            3,
            if https { INTERNET_FLAG_SECURE } else { 0 },
            0,
        );
        if connect.is_null() {
            let e = GetLastError();
            InternetCloseHandle(session);
            return Err(format!("连接服务器失败（Win32={}）", e));
        }
        set_inet_timeouts(connect, timeout_ms);
        let flags = INTERNET_FLAG_RELOAD
            | INTERNET_FLAG_NO_CACHE_WRITE
            | INTERNET_FLAG_NO_UI
            | INTERNET_FLAG_KEEP_CONNECTION
            | if https { INTERNET_FLAG_SECURE } else { 0 };
        let req = HttpOpenRequestW(
            connect,
            wide("GET").as_ptr(),
            wide(&path).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
            0,
        );
        if req.is_null() {
            let e = GetLastError();
            InternetCloseHandle(connect);
            InternetCloseHandle(session);
            return Err(format!("创建请求失败（Win32={}）", e));
        }
        set_inet_timeouts(req, timeout_ms);
        let hdr_w = if headers.trim().is_empty() {
            None
        } else {
            Some(wide(headers))
        };
        let ok = HttpSendRequestW(
            req,
            hdr_w.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null()),
            hdr_w.as_ref().map(|v| (v.len() - 1) as u32).unwrap_or(0),
            std::ptr::null(),
            0,
        );
        if ok == 0 {
            let e = GetLastError();
            InternetCloseHandle(req);
            InternetCloseHandle(connect);
            InternetCloseHandle(session);
            return Err(format!("发送请求失败（Win32={}）", e));
        }
        let mut status: u32 = 0;
        let mut slen = std::mem::size_of::<u32>() as u32;
        let _ = HttpQueryInfoW(
            req,
            19 | 0x2000_0000,
            &mut status as *mut u32 as *mut c_void,
            &mut slen,
            std::ptr::null_mut(),
        );
        let mut buf = [0u8; 16 * 1024];
        if (200..300).contains(&status) {
            let mut file = match std::fs::File::create(dest_path) {
                Ok(f) => f,
                Err(e) => {
                    InternetCloseHandle(req);
                    InternetCloseHandle(connect);
                    InternetCloseHandle(session);
                    return Err(format!("写入文件失败：{}", e));
                }
            };
            let mut total = 0u64;
            loop {
                let mut read: u32 = 0;
                let r = InternetReadFile(
                    req,
                    buf.as_mut_ptr() as *mut c_void,
                    buf.len() as u32,
                    &mut read,
                );
                if r == 0 {
                    let e = GetLastError();
                    drop(file);
                    let _ = std::fs::remove_file(dest_path);
                    InternetCloseHandle(req);
                    InternetCloseHandle(connect);
                    InternetCloseHandle(session);
                    return Err(format!("读取响应失败（Win32={}）", e));
                }
                if read == 0 {
                    break;
                }
                let n = read as usize;
                if total + n as u64 > max_bytes {
                    drop(file);
                    let _ = std::fs::remove_file(dest_path);
                    InternetCloseHandle(req);
                    InternetCloseHandle(connect);
                    InternetCloseHandle(session);
                    return Err("文件超过大小上限".into());
                }
                use std::io::Write as _;
                if let Err(e) = file.write_all(&buf[..n]) {
                    drop(file);
                    let _ = std::fs::remove_file(dest_path);
                    InternetCloseHandle(req);
                    InternetCloseHandle(connect);
                    InternetCloseHandle(session);
                    return Err(format!("写入文件失败：{}", e));
                }
                total += n as u64;
                on_progress(total);
            }
            drop(file);
            InternetCloseHandle(req);
            InternetCloseHandle(connect);
            InternetCloseHandle(session);
            Ok((status, total, Vec::new()))
        } else {
            let mut err_body = Vec::new();
            loop {
                let mut read: u32 = 0;
                let r = InternetReadFile(
                    req,
                    buf.as_mut_ptr() as *mut c_void,
                    buf.len() as u32,
                    &mut read,
                );
                if r == 0 || read == 0 {
                    break;
                }
                let n = read as usize;
                if err_body.len() < 8192 {
                    let take = n.min(8192 - err_body.len());
                    err_body.extend_from_slice(&buf[..take]);
                }
            }
            InternetCloseHandle(req);
            InternetCloseHandle(connect);
            InternetCloseHandle(session);
            Ok((status, 0, err_body))
        }
    }
}

// ---------------- 可执行文件版本资源（识别被改名的游戏目录） ----------------
#[link(name = "version")]
extern "system" {
    fn GetFileVersionInfoSizeW(lptstr_filename: *const u16, lpdw_handle: *mut u32) -> u32;
    fn GetFileVersionInfoW(
        lptstr_filename: *const u16,
        dw_handle: u32,
        dw_len: u32,
        lp_data: *mut c_void,
    ) -> BOOL;
    fn VerQueryValueW(
        p_block: *const c_void,
        lp_sub_block: *const u16,
        lplp_buffer: *mut *mut c_void,
        pu_len: *mut u32,
    ) -> BOOL;
}

/// 读取 exe 的版本资源字符串（ProductName / FileDescription / OriginalFilename 等）。
/// 仅读取 exe 自身的版本资源块，不加载或执行该程序。
pub fn file_version_fields(path: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(meta) = std::fs::metadata(path) else {
        return out;
    };
    if !meta.is_file() || meta.len() < 1024 || meta.len() > 512 * 1024 * 1024 {
        return out;
    }
    unsafe {
        let wpath = wide(path);
        let mut handle = 0u32;
        let size = GetFileVersionInfoSizeW(wpath.as_ptr(), &mut handle);
        if size == 0 || size > 8 * 1024 * 1024 {
            return out;
        }
        let mut block = vec![0u8; size as usize];
        if GetFileVersionInfoW(wpath.as_ptr(), 0, size, block.as_mut_ptr() as *mut c_void) == 0 {
            return out;
        }
        // 取翻译表里的语言 / 代码页
        let mut lang = 0x0409u16;
        let mut cp = 0x04b0u16;
        let trans_sub = wide("\\VarFileInfo\\Translation");
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if VerQueryValueW(
            block.as_ptr() as *const c_void,
            trans_sub.as_ptr(),
            &mut ptr,
            &mut len,
        ) != 0
            && !ptr.is_null()
            && len >= 4
        {
            let words = std::slice::from_raw_parts(ptr as *const u16, 2);
            if words[0] != 0 {
                lang = words[0];
                cp = words[1];
            }
        }
        for key in [
            "ProductName",
            "FileDescription",
            "OriginalFilename",
            "InternalName",
            "CompanyName",
        ] {
            let sub = wide(&format!("\\StringFileInfo\\{:04x}{:04x}\\{}", lang, cp, key));
            let mut p: *mut c_void = std::ptr::null_mut();
            let mut l = 0u32;
            if VerQueryValueW(
                block.as_ptr() as *const c_void,
                sub.as_ptr(),
                &mut p,
                &mut l,
            ) == 0
                || p.is_null()
                || l == 0
            {
                continue;
            }
            let u16_len = (l as usize) * 2;
            let raw = std::slice::from_raw_parts(p as *const u16, u16_len);
            let text = from_wide(raw).trim().to_string();
            if text.is_empty() || text.len() > 120 {
                continue;
            }
            if text.chars().any(|c| c.is_control()) {
                continue;
            }
            out.push((key.to_string(), text));
        }
    }
    out
}
