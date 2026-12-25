//! WASAPI（Core Audio）按进程会话静音：只作用于默认播放设备上该 PID 的会话，
//! 不动系统主音量，也不影响其它程序。
use windows::core::Interface;
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

/// 把该 PID 的所有音频会话设为静音 / 取消静音。
/// 返回 `Some(was_all_muted)` 表示找到了至少一个会话（`was_all_muted` = 调用前是否全部已静音）；`None` = 没找到会话。
pub fn set_muted(pid: u32, muted: bool) -> Option<bool> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        inner(pid, muted).ok().flatten()
    }
}

unsafe fn inner(pid: u32, muted: bool) -> Result<Option<bool>, ()> {
    let enumerator: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|_| ())?;
    let device = enumerator
        .GetDefaultAudioEndpoint(eRender, eConsole)
        .map_err(|_| ())?;
    let mgr: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None).map_err(|_| ())?;
    let sessions = mgr.GetSessionEnumerator().map_err(|_| ())?;
    let count = sessions.GetCount().unwrap_or(0);

    let mut found = false;
    let mut all_were_muted = true;
    for i in 0..count {
        let Ok(ctrl) = sessions.GetSession(i) else {
            continue;
        };
        let Ok(c2) = ctrl.cast::<IAudioSessionControl2>() else {
            continue;
        };
        if c2.GetProcessId().unwrap_or(0) != pid {
            continue;
        }
        let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() else {
            continue;
        };
        let was = vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        if !was {
            all_were_muted = false;
        }
        let _ = vol.SetMute(muted, std::ptr::null());
        found = true;
    }
    Ok(if found { Some(all_were_muted) } else { None })
}

/// 切换该进程所有音频会话的静音状态：全静音 → 全部取消静音；否则 → 全部静音。
/// 返回 `Some(now_muted)`；`None` 表示该进程当前没有音频会话。
pub fn toggle_muted(pid: u32) -> Option<bool> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let was_all = inner(pid, false).ok().flatten()?;
        if was_all {
            let _ = inner(pid, false);
            Some(false)
        } else {
            let _ = inner(pid, true);
            Some(true)
        }
    }
}
