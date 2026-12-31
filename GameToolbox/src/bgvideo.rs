//! 动态背景视频（v0.22）：内嵌一段竖屏循环 MP4（ROG Ally 720×1280@24fps，10s），
//! 主题选「动态背景」时由 Windows Media Foundation（IMFSourceReader）解码成 32bpp 帧，
//! 渲染器把最新帧按 cover 方式铺满面板底层，再叠半透明 UI。
//!
//! 设计目标：省内存、省 CPU —— 只有面板展开且主题为动态背景时才启动解码线程；
//! 收起面板 / 切回默认主题立即停线程并释放帧缓存；同一时间只保留 1 帧（~3.7MB）。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// 内嵌背景视频（单 exe 交付，首次启用时释放到数据目录，避免每帧读磁盘 MP4 之外的多余资源）。
pub const EMBEDDED_MP4: &[u8] = include_bytes!("../resources/theme_bg.mp4");
const ASSET_NAME: &str = "theme_bg.mp4";

/// 解码出的一帧：`pixels` 为自上而下的 0xFFRRGGBB（32bpp DIB 可直接混色）。
pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub pixels: Vec<u32>,
}

struct Shared {
    frame: Mutex<Option<Arc<Frame>>>,
    stop: AtomicBool,
    error: Mutex<Option<String>>,
}

/// 背景视频控制器（界面线程持有）。
pub struct BgVideo {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    active: bool,
    /// 外部期望状态（主题=video 且面板可见）；与 active 分开以记录「已失败不重试」
    desired: bool,
    failed: bool,
}

impl BgVideo {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Shared {
                frame: Mutex::new(None),
                stop: AtomicBool::new(false),
                error: Mutex::new(None),
            }),
            thread: None,
            active: false,
            desired: false,
            failed: false,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// 取最新帧（没有则 None）。Arc 克隆很轻，渲染期间不持有锁。
    pub fn frame(&self) -> Option<Arc<Frame>> {
        self.shared.frame.lock().ok().and_then(|g| g.clone())
    }

    pub fn has_frame(&self) -> bool {
        self.shared
            .frame
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false)
    }

    /// 取出错误并进入「失败」状态（停止线程、释放帧缓存；同一次启用内不反复重试）。
    pub fn poll_error(&mut self) -> Option<String> {
        let err = self.shared.error.lock().ok().and_then(|mut g| g.take())?;
        self.stop_thread();
        self.failed = true;
        Some(err)
    }

    /// 按需启动 / 停止解码线程，幂等。
    pub fn set_active(&mut self, want: bool) {
        if want == self.desired {
            return;
        }
        self.desired = want;
        if !want {
            self.failed = false;
            self.stop_thread();
            return;
        }
        if self.failed || self.active {
            return;
        }
        self.active = true;
        if let Ok(mut e) = self.shared.error.lock() {
            *e = None;
        }
        self.shared.stop.store(false, Ordering::Relaxed);
        match ensure_asset() {
            Ok(path) => {
                let shared = self.shared.clone();
                let handle = std::thread::Builder::new()
                    .name("gt-bgvideo".into())
                    .spawn(move || decode_thread(path, shared));
                match handle {
                    Ok(h) => self.thread = Some(h),
                    Err(e) => {
                        self.fail(format!("背景视频线程启动失败：{}", e));
                    }
                }
            }
            Err(e) => self.fail(e),
        }
    }

    fn fail(&mut self, msg: String) {
        if let Ok(mut e) = self.shared.error.lock() {
            *e = Some(msg);
        }
        self.active = false;
        self.failed = true;
    }

    fn stop_thread(&mut self) {
        self.active = false;
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
        if let Ok(mut g) = self.shared.frame.lock() {
            *g = None;
        }
        self.shared.stop.store(false, Ordering::Relaxed);
    }
}

impl Default for BgVideo {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for BgVideo {
    fn drop(&mut self) {
        self.stop_thread();
    }
}

/// 把内嵌 MP4 释放到 `%LOCALAPPDATA%/GameToolbox/backgrounds/theme_bg.mp4`（已存在且长度一致时复用）。
fn ensure_asset() -> Result<PathBuf, String> {
    let dir = crate::store::data_dir().join("backgrounds");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建背景目录失败：{}", e))?;
    let path = dir.join(ASSET_NAME);
    let ok = std::fs::metadata(&path)
        .map(|m| m.len() as usize == EMBEDDED_MP4.len())
        .unwrap_or(false);
    if !ok {
        std::fs::write(&path, EMBEDDED_MP4).map_err(|e| format!("释放背景视频失败：{}", e))?;
    }
    Ok(path)
}

// ============================================================ Windows Media Foundation 解码

#[cfg(windows)]
fn decode_thread(path: PathBuf, shared: Arc<Shared>) {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    if let Err(e) = unsafe { windows::Win32::Media::MediaFoundation::MFStartup(windows::Win32::Media::MediaFoundation::MF_VERSION, windows::Win32::Media::MediaFoundation::MFSTARTUP_LITE) } {
        if let Ok(mut slot) = shared.error.lock() {
            *slot = Some(format!("Media Foundation 初始化失败：{}", e.message()));
        }
        return;
    }
    let mut got_any = false;
    while !shared.stop.load(Ordering::Relaxed) {
        let first_loop = !got_any;
        match decode_once(&path, &shared, &mut got_any) {
            Ok(()) => {}
            Err(e) => {
                if first_loop && !got_any {
                    if let Ok(mut slot) = shared.error.lock() {
                        *slot = Some(e);
                    }
                    break;
                }
                // 已经出过画面：短暂停后重试（如文件被占用 / 设备切换）
                for _ in 0..10 {
                    if shared.stop.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
    }
    unsafe {
        let _ = windows::Win32::Media::MediaFoundation::MFShutdown();
    }
}

#[cfg(not(windows))]
fn decode_thread(_path: PathBuf, shared: Arc<Shared>) {
    if let Ok(mut e) = shared.error.lock() {
        *e = Some("当前平台不支持背景视频解码".into());
    }
}

#[cfg(windows)]
fn decode_once(path: &PathBuf, shared: &Arc<Shared>, got_any: &mut bool) -> Result<(), String> {
    use std::time::{Duration, Instant};
    use windows::core::HSTRING;
    use windows::Win32::Media::MediaFoundation::*;

    let url = HSTRING::from(path.to_string_lossy().to_string());
    // 关闭 DXVA（走 CPU 解码即可，720p@24fps 占用极低），避免依赖显卡驱动 / D3D 设备管理。
    let mut attrs_opt: Option<IMFAttributes> = None;
    unsafe {
        MFCreateAttributes(&mut attrs_opt, 1).map_err(|e| format!("创建背景视频属性失败：{}", e.message()))?;
    }
    let attrs = attrs_opt.ok_or_else(|| "创建背景视频属性失败".to_string())?;
    unsafe {
        let _ = attrs.SetUINT32(&MF_SOURCE_READER_DISABLE_DXVA, 1);
    }
    let reader: IMFSourceReader = unsafe {
        MFCreateSourceReaderFromURL(&url, &attrs)
            .map_err(|e| format!("打开背景视频失败：{}", e.message()))?
    };
    unsafe {
        let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
        let _ = reader.SetStreamSelection(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, true);
        let _ = reader.SetStreamSelection(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32, false);
        let mt: IMFMediaType = MFCreateMediaType().map_err(|e| e.to_string())?;
        mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
        // 直接要解码器原生 NV12（YUV420），由我们自己转 RGB32：不依赖系统视频处理器 MFT，
        // 在精简版 / 无硬件解码驱动的 Windows 上也能稳定播放。
        mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).map_err(|e| e.to_string())?;
        reader
            .SetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, None, &mt)
            .map_err(|e| format!("设置背景视频输出格式失败：{}", e.message()))?;
    }
    let cur = unsafe { reader.GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32) }
        .map_err(|e| e.to_string())?;
    let size = unsafe { cur.GetUINT64(&MF_MT_FRAME_SIZE) }.map_err(|e| e.to_string())?;
    let w = (size >> 32) as usize;
    let h = (size & 0xFFFF_FFFF) as usize;
    if w == 0 || h == 0 || w > 4096 || h > 4096 || w % 2 != 0 || h % 2 != 0 {
        return Err(format!("背景视频尺寸异常：{}×{}", w, h));
    }
    let stride = unsafe { cur.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
        .map(|v| v as i32)
        .unwrap_or(w as i32);
    let bottom_up = stride < 0;
    let stride_abs = stride.unsigned_abs() as usize;
    if stride_abs < w {
        return Err(format!("背景视频步长异常：{}", stride));
    }

    let start = Instant::now();
    let mut base_pts: Option<i64> = None;
    let mut consecutive_err: u32 = 0;
    // 帧缓冲复用：旧帧 Arc 已被渲染器释放时直接回收像素 Vec，避免 24fps 下每帧 3.7MB 堆分配抖动
    let mut reuse: Option<Vec<u32>> = None;
    loop {
        if shared.stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let mut flags: u32 = 0;
        let mut ts: i64 = 0;
        let mut sample: Option<IMFSample> = None;
        let hr = unsafe {
            reader.ReadSample(
                MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                0,
                None,
                Some(&mut flags),
                Some(&mut ts),
                Some(&mut sample),
            )
        };
        if let Err(e) = hr {
            consecutive_err += 1;
            if consecutive_err > 3 {
                return Err(format!("读取背景视频失败：{}", e.message()));
            }
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
            return Ok(());
        }
        let Some(sample) = sample else {
            continue; // 流切换 / 音视频交错时可能没有视频帧
        };
        let buf = reuse.take().unwrap_or_else(|| vec![0u32; w * h]);
        let frame = match copy_sample_nv12(&sample, w, h, stride_abs, bottom_up, buf) {
            Ok(f) => f,
            Err(e) => {
                consecutive_err += 1;
                if consecutive_err > 3 {
                    return Err(e);
                }
                continue;
            }
        };
        consecutive_err = 0;
        // 按视频 PTS 控制节奏（100ns 单位），循环播放时以本轮第一帧为基准
        let base = *base_pts.get_or_insert(ts);
        let target = Duration::from_nanos(((ts - base).max(0) as u64).saturating_mul(100));
        let elapsed = start.elapsed();
        if target > elapsed {
            let wait = target - elapsed;
            if wait > Duration::from_millis(120) {
                // 异常 PTS 跳变时避免长时间卡住
                std::thread::sleep(Duration::from_millis(24));
            } else if wait > Duration::from_millis(1) {
                std::thread::sleep(wait - Duration::from_millis(1));
            }
        }
        let old = match shared.frame.lock() {
            Ok(mut g) => g.replace(Arc::new(frame)),
            Err(_) => None,
        };
        if let Some(old) = old {
            if let Ok(f) = Arc::try_unwrap(old) {
                reuse = Some(f.pixels);
            }
        }
        *got_any = true;
    }
}

/// NV12（Y 平面 + UV 交错平面）→ 0xFFRRGGBB，按 BT.709 限量范围矩阵换算。
#[cfg(windows)]
fn copy_sample_nv12(
    sample: &windows::Win32::Media::MediaFoundation::IMFSample,
    w: usize,
    h: usize,
    stride: usize,
    bottom_up: bool,
    mut pixels: Vec<u32>,
) -> Result<Frame, String> {
    use windows::Win32::Media::MediaFoundation::IMFMediaBuffer;
    let buf: IMFMediaBuffer = unsafe { sample.ConvertToContiguousBuffer() }.map_err(|e| e.to_string())?;
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut len: u32 = 0;
    unsafe {
        buf.Lock(&mut ptr, None, Some(&mut len)).map_err(|e| e.to_string())?;
    }
    let uv_off = stride * h;
    let need = uv_off + stride * (h / 2);
    if ptr.is_null() || (len as usize) < need {
        unsafe {
            let _ = buf.Unlock();
        }
        return Err(format!("背景视频缓冲长度不足：{} 字节", len));
    }
    let src = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
    if pixels.len() < w * h {
        pixels.resize(w * h, 0);
    }
    let half_h = h / 2;
    for y in 0..h {
        let sy = if bottom_up { h - 1 - y } else { y };
        let yrow = &src[sy * stride..sy * stride + w];
        let uvy = if bottom_up { half_h - 1 - (y / 2) } else { y / 2 };
        let uvrow = &src[uv_off + uvy * stride..uv_off + uvy * stride + w];
        let dst = &mut pixels[y * w..(y + 1) * w];
        // UV 每两个像素共用一组：成对处理，UV 换算只做一次
        for px in 0..(w / 2) {
            let u = uvrow[px * 2] as i32 - 128;
            let v = uvrow[px * 2 + 1] as i32 - 128;
            let rv = 459 * v;
            let guv = -55 * u - 136 * v;
            let buv = 541 * u;
            for k in 0..2 {
                let x = px * 2 + k;
                let c = (yrow[x] as i32 - 16).max(0) * 298 + 128;
                let r = ((c + rv) >> 8).clamp(0, 255) as u32;
                let g = ((c + guv) >> 8).clamp(0, 255) as u32;
                let b = ((c + buv) >> 8).clamp(0, 255) as u32;
                dst[x] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
            }
        }
    }
    unsafe {
        let _ = buf.Unlock();
    }
    Ok(Frame { w, h, pixels })
}

/// 诊断用：在 Windows 上解码第一帧并输出统计信息（用于核对朝向 / 通道顺序）。
/// 由 `GT_BG_TEST=<输出txt路径>` 触发，正常使用不会走到。
#[cfg(windows)]
pub fn debug_first_frame(out_txt: &str) -> String {
    use std::sync::atomic::AtomicBool;
    let shared = Arc::new(Shared {
        frame: Mutex::new(None),
        stop: AtomicBool::new(false),
        error: Mutex::new(None),
    });
    let path = match ensure_asset() {
        Ok(p) => p,
        Err(e) => return format!("ERR {}", e),
    };
    let s2 = shared.clone();
    let h = std::thread::spawn(move || decode_thread(path, s2));
    let mut frame = None;
    for _ in 0..200 {
        if let Some(f) = shared.frame.lock().ok().and_then(|g| g.clone()) {
            frame = Some(f);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    shared.stop.store(true, Ordering::Relaxed);
    let _ = h.join();
    let err = shared.error.lock().ok().and_then(|g| g.clone());
    let Some(f) = frame else {
        return format!("ERR no frame, err={:?}", err);
    };
    let stats = frame_stats(&f);
    let res = format!("OK {}\n", stats);
    let _ = std::fs::write(out_txt, &res);
    res
}

#[cfg(windows)]
fn frame_stats(f: &Frame) -> String {
    let avg = |x0: usize, y0: usize, x1: usize, y1: usize| -> (f32, f32, f32) {
        let mut r = 0u64;
        let mut g = 0u64;
        let mut b = 0u64;
        let mut n = 0u64;
        for y in y0..y1 {
            for x in x0..x1 {
                let p = f.pixels[y * f.w + x];
                r += ((p >> 16) & 0xFF) as u64;
                g += ((p >> 8) & 0xFF) as u64;
                b += (p & 0xFF) as u64;
                n += 1;
            }
        }
        let n = n.max(1) as f32;
        (r as f32 / n, g as f32 / n, b as f32 / n)
    };
    let qh = f.h / 8;
    let qw = f.w / 8;
    let t = avg(0, 0, f.w, qh);
    let b = avg(0, f.h - qh, f.w, f.h);
    let l = avg(0, 0, qw, f.h);
    let r = avg(f.w - qw, 0, f.w, f.h);
    let a = avg(0, 0, f.w, f.h);
    format!(
        "{}x{} top=({:.1},{:.1},{:.1}) bottom=({:.1},{:.1},{:.1}) left=({:.1},{:.1},{:.1}) right=({:.1},{:.1},{:.1}) all=({:.1},{:.1},{:.1})",
        f.w, f.h, t.0, t.1, t.2, b.0, b.1, b.2, l.0, l.1, l.2, r.0, r.1, r.2, a.0, a.1, a.2
    )
}

#[cfg(not(windows))]
pub fn debug_first_frame(_out_txt: &str) -> String {
    "ERR unsupported".into()
}
