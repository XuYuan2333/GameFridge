//! 与注入到游戏里的 gtlimiter DLL 之间的共享内存（内存映射文件 "Local\GameToolboxLimiter"）。
//! 布局必须与 native/gtlimiter.c 的 GtlState 一致（pack=1）：
//!   0 magic(4) | 4 targetFps | 8 gamePid | 12 heartbeatMs | 16 hookPid | 20 dllReady |
//!   24 dllError | 28 hookedApi | 32 frameCount(8) | 40 fpsX10 | 44 pad |
//!   48 frameWrite | 52 frameTimesUs[256]（微秒，环形缓冲）
use crate::native::{self, HANDLE};

pub const MAP_NAME: &str = "Local\\GameToolboxLimiter";
pub const MAGIC: i32 = 0x4754_4C4D; // 'GTLM'
const SIZE: usize = 4096;

pub const OFF_MAGIC: usize = 0;
pub const OFF_TARGET_FPS: usize = 4;
pub const OFF_GAME_PID: usize = 8;
pub const OFF_HEARTBEAT_MS: usize = 12;
pub const OFF_HOOK_PID: usize = 16;
pub const OFF_DLL_READY: usize = 20;
pub const OFF_DLL_ERROR: usize = 24;
pub const OFF_HOOKED_API: usize = 28;
pub const OFF_FRAME_COUNT: usize = 32;
pub const OFF_FPS_X10: usize = 40;
pub const OFF_FRAME_WRITE: usize = 48;
pub const OFF_FRAME_TIMES: usize = 52;
pub const FRAME_RING: usize = 256;

pub struct Shm {
    mapping: HANDLE,
    ptr: *mut u8,
}

// 共享内存指针只在本进程内使用（跨线程访问靠 Send 包装；读写用 volatile，无需原子）。
unsafe impl Send for Shm {}

impl Shm {
    pub fn open_or_create() -> Option<Self> {
        unsafe {
            let h = native::create_file_mapping(MAP_NAME, SIZE as u32);
            if h.is_null() {
                return None;
            }
            let p = native::MapViewOfFile(h, 0x0006 /* READ|WRITE */, 0, 0, SIZE) as *mut u8;
            if p.is_null() {
                native::CloseHandle(h);
                return None;
            }
            let shm = Self { mapping: h, ptr: p };
            if shm.read_i32(OFF_MAGIC) != MAGIC {
                shm.write_i32(OFF_MAGIC, MAGIC);
            }
            Some(shm)
        }
    }

    pub fn is_open(&self) -> bool {
        !self.ptr.is_null()
    }

    fn read_i32(&self, off: usize) -> i32 {
        if self.ptr.is_null() {
            return 0;
        }
        unsafe { std::ptr::read_volatile(self.ptr.add(off) as *const i32) }
    }

    fn read_i64(&self, off: usize) -> i64 {
        if self.ptr.is_null() {
            return 0;
        }
        unsafe { std::ptr::read_volatile(self.ptr.add(off) as *const i64) }
    }

    pub fn write_i32(&self, off: usize, value: i32) {
        if !self.ptr.is_null() {
            unsafe { std::ptr::write_volatile(self.ptr.add(off) as *mut i32, value) }
        }
    }

    pub fn write_i64(&self, off: usize, value: i64) {
        if !self.ptr.is_null() {
            unsafe { std::ptr::write_volatile(self.ptr.add(off) as *mut i64, value) }
        }
    }

    pub fn game_pid(&self) -> i32 {
        self.read_i32(OFF_GAME_PID)
    }
    pub fn hook_pid(&self) -> i32 {
        self.read_i32(OFF_HOOK_PID)
    }
    pub fn dll_ready(&self) -> i32 {
        self.read_i32(OFF_DLL_READY)
    }
    pub fn dll_error(&self) -> i32 {
        self.read_i32(OFF_DLL_ERROR)
    }
    pub fn hooked_api(&self) -> i32 {
        self.read_i32(OFF_HOOKED_API)
    }
    pub fn frame_count(&self) -> i64 {
        self.read_i64(OFF_FRAME_COUNT)
    }

    fn read_u32(&self, off: usize) -> u32 {
        if self.ptr.is_null() {
            return 0;
        }
        unsafe { std::ptr::read_volatile(self.ptr.add(off) as *const u32) }
    }

    pub fn frame_write(&self) -> i32 {
        self.read_i32(OFF_FRAME_WRITE)
    }

    /// 读取最近最多 256 帧的呈现间隔（微秒）。无数据时返回空。
    pub fn recent_frame_times(&self) -> Vec<u32> {
        let written = self.frame_write();
        if written <= 0 || self.ptr.is_null() {
            return Vec::new();
        }
        let n = (written as usize).min(FRAME_RING);
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let idx = (written as usize).wrapping_sub(n).wrapping_add(i) & (FRAME_RING - 1);
            let v = self.read_u32(OFF_FRAME_TIMES + idx * 4);
            if v > 0 && v < 1_000_000 {
                out.push(v);
            }
        }
        out
    }

    /// 读取从 `start_write`（frame_write 快照）之后写入的帧间隔（最多保留最近 256 条）。
    /// 只统计当前评估窗口内产生的帧，避免上一档试验残留的慢帧污染 p99。
    pub fn frame_times_since(&self, start_write: i32) -> Vec<u32> {
        let end = self.frame_write();
        if self.ptr.is_null() {
            return Vec::new();
        }
        let avail = (end as u32).wrapping_sub(start_write.max(0) as u32);
        if avail == 0 {
            return Vec::new();
        }
        let n = (avail as usize).min(FRAME_RING);
        let base = (end as u32).wrapping_sub(n as u32);
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let idx = (base.wrapping_add(i as u32) as usize) & (FRAME_RING - 1);
            let v = self.read_u32(OFF_FRAME_TIMES + idx * 4);
            if v > 0 && v < 1_000_000 {
                out.push(v);
            }
        }
        out
    }

    /// 开始一次新的会话时复位 DLL 状态位（hookPid/dllReady/dllError/hookedApi）。
    pub fn reset_hook_state(&self) {
        self.write_i32(OFF_HOOK_PID, 0);
        self.write_i32(OFF_DLL_READY, 0);
        self.write_i32(OFF_DLL_ERROR, 0);
        self.write_i32(OFF_HOOKED_API, 0);
    }

    pub fn write_session(&self, game_pid: u32, target_fps: i32) {
        self.write_i64(OFF_FRAME_COUNT, 0);
        self.write_i32(OFF_FRAME_WRITE, 0);
        self.write_i32(OFF_GAME_PID, game_pid as i32);
        self.write_i32(OFF_TARGET_FPS, target_fps);
        self.touch_heartbeat();
    }

    pub fn touch_heartbeat(&self) {
        let tick = unsafe { native::GetTickCount() } as i32;
        self.write_i32(OFF_HEARTBEAT_MS, tick);
    }

    pub fn set_target_fps(&self, fps: i32) {
        self.write_i32(OFF_TARGET_FPS, fps);
    }

    pub fn mark_loaded(&self, pid: u32) {
        self.write_i32(OFF_HOOK_PID, pid as i32);
        self.write_i32(OFF_DLL_READY, 1);
        self.write_i32(OFF_DLL_ERROR, 0);
        self.write_i32(OFF_HOOKED_API, 1);
    }
}

impl Drop for Shm {
    fn drop(&mut self) {
        unsafe {
            if !self.ptr.is_null() {
                native::UnmapViewOfFile(self.ptr as *const std::ffi::c_void);
            }
            if !self.mapping.is_null() {
                native::CloseHandle(self.mapping);
            }
        }
        self.ptr = std::ptr::null_mut();
        self.mapping = std::ptr::null_mut();
    }
}