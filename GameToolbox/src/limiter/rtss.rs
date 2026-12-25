//! RTSS（RivaTuner Statistics Server）后端：与 Handheld Companion 相同的做法，
//! 通过 RTSSHooks64.dll 的导出函数修改 RTSS 全局配置的 FramerateLimit。
//! 需要机器上已安装 RTSS；RTSS 必须早于游戏启动才能挂接到游戏。
use crate::native;
use std::ffi::{c_char, c_void, CString};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

type LoadProfileFn = unsafe extern "system" fn(*const c_char);
type GetPropFn = unsafe extern "system" fn(*const c_char, *mut c_void, u32) -> i32;
type SetPropFn = unsafe extern "system" fn(*const c_char, *mut c_void, u32) -> i32;
type UpdateProfilesFn = unsafe extern "system" fn();

struct Api {
    load_profile: LoadProfileFn,
    save_profile: LoadProfileFn,
    get_prop: GetPropFn,
    set_prop: SetPropFn,
    update_profiles: UpdateProfilesFn,
}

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

fn load_api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let dir = install_dir()?;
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
    })
    .as_ref()
}

pub fn ensure_running() -> Result<(), String> {
    if running().is_some() {
        return Ok(());
    }
    let dir = install_dir().ok_or_else(|| {
        "未检测到 RTSS（RivaTuner Statistics Server），请先安装，或把引擎切换为「内置引擎」。".to_string()
    })?;
    let exe = dir.join("RTSS.exe");
    if !native::shell_execute_minimized(&exe.to_string_lossy(), &dir.to_string_lossy()) {
        return Err("启动 RTSS 失败。".into());
    }
    let mut ok = false;
    for _ in 0..50 {
        thread::sleep(Duration::from_millis(100));
        if running().is_some() {
            ok = true;
            break;
        }
    }
    if !ok {
        return Err("已尝试启动 RTSS，但没有等到它的进程出现。".into());
    }
    thread::sleep(Duration::from_millis(400));
    Ok(())
}

/// 把 RTSS 全局配置的帧率上限设为 fps（0 = 关闭）。
pub fn apply(fps: i32) -> Result<(), String> {
    ensure_running()?;
    let api = load_api().ok_or_else(|| "加载 RTSS 接口失败（未安装或版本不兼容）。".to_string())?;
    unsafe {
        let empty = CString::new("").unwrap();
        (api.load_profile)(empty.as_ptr());
        let name = CString::new("FramerateLimit").unwrap();
        let mut buf: i32 = 0;
        if (api.get_prop)(name.as_ptr(), &mut buf as *mut i32 as *mut c_void, 4) == 0 {
            return Err("RTSS 没有返回 FramerateLimit 属性，可能版本不兼容。".into());
        }
        buf = fps.max(0);
        if (api.set_prop)(name.as_ptr(), &mut buf as *mut i32 as *mut c_void, 4) == 0 {
            return Err("RTSS 拒绝写入 FramerateLimit。".into());
        }
        (api.save_profile)(empty.as_ptr());
        (api.update_profiles)();
    }
    Ok(())
}

pub fn try_get_global_limit() -> Option<i32> {
    running()?;
    let api = load_api()?;
    unsafe {
        let empty = CString::new("").unwrap();
        (api.load_profile)(empty.as_ptr());
        let name = CString::new("FramerateLimit").unwrap();
        let mut buf: i32 = 0;
        if (api.get_prop)(name.as_ptr(), &mut buf as *mut i32 as *mut c_void, 4) == 0 {
            return None;
        }
        Some(buf)
    }
}