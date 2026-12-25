//! ROG Ally 掌机控制中心联动侦测：后台线程盯住前台窗口，并扫描可见的 Armoury Crate 家族窗口。
//! 当 Armoury Crate SE / Command Center 被硬件按钮呼出时，通知 UI 在右侧并排显示工具箱。
use crate::native;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

#[derive(Clone, Debug, Default)]
pub struct CompanionInfo {
    /// 当前是否检测到 ROG 控制中心 / Command Center 覆盖层
    pub present: bool,
    /// 判定依据：命中的进程名与窗口标题
    pub process: String,
    pub title: String,
    pub pid: u32,
    /// 最近一次前台窗口（供设置页排查）
    pub last_foreground: String,
    /// 诊断：当前可见的最大 Armoury 家族窗口（进程 · 标题 · 宽高占比 @位置）
    pub probe: String,
}

fn process_matches(name: &str) -> bool {
    let l = name.to_lowercase();
    // ArmouryCrate.exe / ArmouryCrateSE.exe / ArmouryCrate.UserSessionHelper.exe / ACSE*.exe
    if l.contains("armoury") || l.contains("acse") || l.contains("acsw") {
        return true;
    }
    l == "ac.exe" || l == "acsews.exe"
}

fn title_matches(title: &str) -> bool {
    if title.is_empty() {
        return false;
    }
    let l = title.to_lowercase();
    l.contains("command center")
        || l.contains("commandcenter")
        || title.contains("控制中心")
        || title.contains("奥创控制")
}

fn title_is_main_app(title: &str) -> bool {
    let t = title.trim().to_lowercase();
    t == "armoury crate se" || t == "armoury crate" || t.starts_with("armoury crate se -")
}

/// 几何特征：Command Center 是左侧停靠的覆盖层（约占屏幕宽 25%~68%、高 ≥45%，且不是全屏主程序）。
/// 返回值：0 = 不像；1 = 尺寸像覆盖层；2 = 左侧停靠覆盖层（最强特征）。
fn geometry_kind(x: i32, y: i32, w: i32, h: i32, sw: i32, sh: i32) -> u8 {
    if w <= 0 || h <= 0 || sw <= 0 || sh <= 0 {
        return 0;
    }
    let aw = w as f32 / sw as f32;
    let ah = h as f32 / sh as f32;
    let area = aw * ah;
    if area >= 0.80 || y < 0 {
        return 0; // 全屏 / 最大化（Armoury Crate SE 主程序）
    }
    let left_docked = (x as f32) <= sw as f32 * 0.12;
    if left_docked && aw >= 0.20 && aw <= 0.70 && ah >= 0.45 {
        return 2;
    }
    if area >= 0.15 && area <= 0.62 && aw >= 0.25 && ah >= 0.40 {
        return 1;
    }
    0
}

fn rect_of(h: native::HWND) -> Option<(i32, i32, i32, i32)> {
    let mut r = native::RECT::default();
    unsafe {
        if native::GetWindowRect(h, &mut r) == 0 {
            return None;
        }
    }
    Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
}

fn fmt_win(process: &str, title: &str, x: i32, y: i32, w: i32, h: i32, sw: i32, sh: i32) -> String {
    let aw = (w as f32 * 100.0 / sw.max(1) as f32).round() as i32;
    let ah = (h as f32 * 100.0 / sh.max(1) as f32).round() as i32;
    format!(
        "{} · {} · {}%×{}% @({},{})",
        if process.is_empty() { "?" } else { process },
        if title.trim().is_empty() { "(无标题)" } else { title },
        aw,
        ah,
        x,
        y
    )
}

struct ScanCtx {
    me: u32,
    sw: i32,
    sh: i32,
    hit: Option<(String, String, u32)>,
}

unsafe extern "system" fn scan_proc(h: native::HWND, lp: native::LPARAM) -> native::BOOL {
    let ctx = &mut *(lp as *mut ScanCtx);
    if ctx.hit.is_some() {
        return 0;
    }
    if native::IsWindowVisible(h) == 0 || native::is_iconic(h) {
        return 1;
    }
    let mut r = native::RECT::default();
    if native::GetWindowRect(h, &mut r) == 0 {
        return 1;
    }
    let w = r.right - r.left;
    let hgt = r.bottom - r.top;
    if w < ctx.sw / 8 || hgt < ctx.sh / 6 {
        return 1;
    }
    let mut pid: u32 = 0;
    native::GetWindowThreadProcessId(h, &mut pid);
    if pid == 0 || pid == ctx.me {
        return 1;
    }
    let process = native::process_name(pid).unwrap_or_default();
    let title = native::window_title_of(h);
    let p_hit = process_matches(&process);
    let t_hit = title_matches(&title);
    if !p_hit && !t_hit {
        return 1;
    }
    let geo = geometry_kind(r.left, r.top, w, hgt, ctx.sw, ctx.sh);
    // 强标题命中：Armoury 家族进程的窗口标题明确写着 Command Center / 控制中心，
    // 即使覆盖层被做成整屏透明窗口也接受（主程序标题 "Armoury Crate SE" 不含这些词）。
    let strong_title = t_hit && p_hit && !title_is_main_app(&title);
    let matched = if strong_title {
        true
    } else {
        match geo {
            2 => t_hit || !title_is_main_app(&title) || process_matches(&process),
            1 => t_hit || (p_hit && !title_is_main_app(&title)),
            _ => false,
        }
    };
    if matched {
        ctx.hit = Some((process, title, pid));
        return 0;
    }
    1
}

fn detect() -> CompanionInfo {
    let sw = unsafe { native::GetSystemMetrics(0).max(1) };
    let sh = unsafe { native::GetSystemMetrics(1).max(1) };
    let me = unsafe { native::GetCurrentProcessId() };
    let mut out = CompanionInfo::default();

    // 1) 前台窗口快速路径：硬件按钮呼出控制中心时它通常会抢到前台
    let fg = unsafe { native::GetForegroundWindow() };
    if !fg.is_null() {
        let mut pid: u32 = 0;
        unsafe { native::GetWindowThreadProcessId(fg, &mut pid) };
        if pid != 0 && pid != me {
            let process = native::process_name(pid).unwrap_or_default();
            let title = native::window_title_of(fg);
            out.last_foreground = if title.trim().is_empty() {
                process.clone()
            } else if process.is_empty() {
                title.clone()
            } else {
                format!("{} · {}", process, title)
            };
            let p_hit = process_matches(&process);
            let t_hit = title_matches(&title);
            if p_hit || t_hit {
                if let Some((x, y, w, h)) = rect_of(fg) {
                    let strong_title = t_hit && p_hit && !title_is_main_app(&title);
                    if strong_title || geometry_kind(x, y, w, h, sw, sh) >= 1 {
                        out.present = true;
                        out.process = process;
                        out.title = title;
                        out.pid = pid;
                        return out;
                    }
                }
            }
        }
    }

    // 2) 枚举可见窗口：覆盖层不抢前台 / 前台仍是游戏时也能发现
    let mut ctx = ScanCtx { me, sw, sh, hit: None };
    unsafe {
        native::EnumWindows(Some(scan_proc), &mut ctx as *mut ScanCtx as native::LPARAM);
    }
    if let Some((process, title, pid)) = ctx.hit {
        out.present = true;
        out.process = process;
        out.title = title;
        out.pid = pid;
    }
    out
}

/// 诊断：当前可见的最大 Armoury 家族窗口（不管是否符合覆盖层尺寸），用于设置页排查。
fn probe_windows(me: u32, sw: i32, sh: i32) -> String {
    struct P {
        me: u32,
        sw: i32,
        sh: i32,
        best: String,
        best_area: i64,
    }
    unsafe extern "system" fn cb(h: native::HWND, lp: native::LPARAM) -> native::BOOL {
        let c = &mut *(lp as *mut P);
        if native::IsWindowVisible(h) == 0 || native::is_iconic(h) {
            return 1;
        }
        let mut r = native::RECT::default();
        if native::GetWindowRect(h, &mut r) == 0 {
            return 1;
        }
        let w = r.right - r.left;
        let hgt = r.bottom - r.top;
        if w < c.sw / 8 || hgt < c.sh / 6 {
            return 1;
        }
        let mut pid: u32 = 0;
        native::GetWindowThreadProcessId(h, &mut pid);
        if pid == 0 || pid == c.me {
            return 1;
        }
        let process = native::process_name(pid).unwrap_or_default();
        let title = native::window_title_of(h);
        if !(process_matches(&process) || title_matches(&title)) {
            return 1;
        }
        let area = w as i64 * hgt as i64;
        if area > c.best_area {
            c.best_area = area;
            c.best = fmt_win(&process, &title, r.left, r.top, w, hgt, c.sw, c.sh);
        }
        1
    }
    let mut p = P { me, sw, sh, best: String::new(), best_area: 0 };
    unsafe {
        native::EnumWindows(Some(cb), &mut p as *mut P as native::LPARAM);
    }
    p.best
}

/// 后台轮询线程：只在检测结果变化时通过 channel 通知并唤醒 UI。
pub fn spawn_watcher(ctx: egui::Context, tx: mpsc::Sender<CompanionInfo>) {
    thread::spawn(move || {
        let me = unsafe { native::GetCurrentProcessId() };
        let mut last_sig: Option<(bool, String, String, u32, String, String)> = None;
        loop {
            let mut info = detect();
            let sw = unsafe { native::GetSystemMetrics(0).max(1) };
            let sh = unsafe { native::GetSystemMetrics(1).max(1) };
            info.probe = probe_windows(me, sw, sh);
            let sig = (
                info.present,
                info.process.clone(),
                info.title.clone(),
                info.pid,
                info.last_foreground.clone(),
                info.probe.clone(),
            );
            let changed = last_sig.as_ref() != Some(&sig);
            if changed {
                last_sig = Some(sig);
                let _ = tx.send(info.clone());
                let _ = ctx.request_repaint();
            }
            // 控制中心打开时更灵敏（90ms），平时 220ms 足够且几乎不占 CPU
            thread::sleep(Duration::from_millis(if info.present { 90 } else { 220 }));
        }
    });
}