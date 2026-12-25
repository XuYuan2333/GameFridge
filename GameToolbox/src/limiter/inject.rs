//! 把原生锁帧 DLL 注入目标游戏进程（CreateRemoteThread + LoadLibraryW）。
//! kernel32.dll 的 LoadLibraryW 地址通过读取目标进程 PE 导出表解析，32/64 位都能处理。
use crate::native::{self, HANDLE, MODULEENTRY32W};
use crate::store;
use std::ffi::c_void;
use std::fs;
use std::path::PathBuf;

const DLL64: &[u8] = include_bytes!("../../resources/gtlimiter_x64.dll");
const DLL86: &[u8] = include_bytes!("../../resources/gtlimiter_x86.dll");

fn is_target_32bit(h: HANDLE) -> Option<bool> {
    let mut wow: i32 = 0;
    let ok = unsafe { native::IsWow64Process(h, &mut wow) };
    if ok == 0 {
        return None;
    }
    Some(wow != 0)
}

pub fn get_module_base(pid: u32, module_name: &str) -> usize {
    unsafe {
        let mut snap = native::CreateToolhelp32Snapshot(
            native::TH32CS_SNAPMODULE | native::TH32CS_SNAPMODULE32,
            pid,
        );
        if snap == native::INVALID_HANDLE_VALUE {
            snap = native::CreateToolhelp32Snapshot(native::TH32CS_SNAPMODULE, pid);
            if snap == native::INVALID_HANDLE_VALUE {
                return 0;
            }
        }
        let mut e = MODULEENTRY32W::default();
        let mut base = 0usize;
        if native::Module32FirstW(snap, &mut e) != 0 {
            loop {
                let name = native::from_wide(&e.sz_module);
                if name.eq_ignore_ascii_case(module_name) {
                    base = e.mod_base_addr as usize;
                    break;
                }
                if native::Module32NextW(snap, &mut e) == 0 {
                    break;
                }
            }
        }
        native::CloseHandle(snap);
        base
    }
}

fn read_mem(h: HANDLE, addr: usize, buf: &mut [u8]) -> bool {
    if addr < 0x10000 {
        return false;
    }
    unsafe {
        native::ReadProcessMemory(
            h,
            addr as *const c_void,
            buf.as_mut_ptr() as *mut c_void,
            buf.len(),
            std::ptr::null_mut(),
        ) != 0
    }
}

/// 读目标进程模块的导出表，返回导出函数在目标进程里的绝对地址。
pub fn resolve_remote_export(h: HANDLE, module_base: usize, export_name: &str) -> usize {
    let b = module_base;
    let mut dos = [0u8; 0x40];
    if !read_mem(h, b, &mut dos) {
        return 0;
    }
    if dos[0] != b'M' || dos[1] != b'Z' {
        return 0;
    }
    let pe_off = i32::from_le_bytes([dos[0x3C], dos[0x3D], dos[0x3E], dos[0x3F]]);
    if pe_off <= 0 || pe_off > 0x10_0000 {
        return 0;
    }
    let mut nt = [0u8; 24 + 0x7C];
    if !read_mem(h, b + pe_off as usize, &mut nt) {
        return 0;
    }
    if nt[0] != b'P' || nt[1] != b'E' || nt[2] != 0 || nt[3] != 0 {
        return 0;
    }
    let opt = 24usize;
    let magic = u16::from_le_bytes([nt[opt], nt[opt + 1]]);
    let dd_off = if magic == 0x20B { opt + 0x70 } else { opt + 0x60 };
    let export_rva = i32::from_le_bytes([
        nt[dd_off],
        nt[dd_off + 1],
        nt[dd_off + 2],
        nt[dd_off + 3],
    ]) as usize;
    if export_rva == 0 {
        return 0;
    }
    let mut exp = [0u8; 40];
    if !read_mem(h, b + export_rva, &mut exp) {
        return 0;
    }
    let num_names = i32::from_le_bytes([exp[24], exp[25], exp[26], exp[27]]);
    let rva_functions = i32::from_le_bytes([exp[28], exp[29], exp[30], exp[31]]) as usize;
    let rva_names = i32::from_le_bytes([exp[32], exp[33], exp[34], exp[35]]) as usize;
    let rva_ordinals = i32::from_le_bytes([exp[36], exp[37], exp[38], exp[39]]) as usize;
    if num_names <= 0 || num_names > 200_000 {
        return 0;
    }
    let mut names = vec![0u8; (num_names as usize) * 4];
    if !read_mem(h, b + rva_names, &mut names) {
        return 0;
    }
    let mut strbuf = [0u8; 64];
    let target = export_name.as_bytes();
    for i in 0..(num_names as usize) {
        let name_rva = i32::from_le_bytes([
            names[i * 4],
            names[i * 4 + 1],
            names[i * 4 + 2],
            names[i * 4 + 3],
        ]) as usize;
        if !read_mem(h, b + name_rva, &mut strbuf) {
            continue;
        }
        let matched = target.len() < strbuf.len()
            && &strbuf[..target.len()] == target
            && strbuf[target.len()] == 0;
        if !matched {
            continue;
        }
        let mut ord = [0u8; 2];
        if !read_mem(h, b + rva_ordinals + i * 2, &mut ord) {
            return 0;
        }
        let idx = u16::from_le_bytes(ord) as usize;
        let mut fnb = [0u8; 4];
        if !read_mem(h, b + rva_functions + idx * 4, &mut fnb) {
            return 0;
        }
        let fn_rva = i32::from_le_bytes(fnb) as usize;
        if fn_rva == 0 {
            return 0;
        }
        return b + fn_rva;
    }
    0
}

pub fn is_limiter_module_loaded(pid: u32) -> bool {
    unsafe {
        let snap = native::CreateToolhelp32Snapshot(
            native::TH32CS_SNAPMODULE | native::TH32CS_SNAPMODULE32,
            pid,
        );
        if snap == native::INVALID_HANDLE_VALUE {
            return false;
        }
        let mut e = MODULEENTRY32W::default();
        let mut found = false;
        if native::Module32FirstW(snap, &mut e) != 0 {
            loop {
                let name = native::from_wide(&e.sz_module);
                if name.to_lowercase().starts_with("gtlimiter_") {
                    found = true;
                    break;
                }
                if native::Module32NextW(snap, &mut e) == 0 {
                    break;
                }
            }
        }
        native::CloseHandle(snap);
        found
    }
}

/// 注入 DLL（按目标进程位数自动选 64 位 / 32 位版本）。
pub fn inject_dll(pid: u32, dll64: &str, dll86: &str) -> Result<(), String> {
    unsafe {
        let h = native::OpenProcess(native::INJECT_ACCESS, 0, pid);
        if h.is_null() {
            let err = native::GetLastError();
            return Err(if err == 5 {
                "无法打开目标进程（拒绝访问）。若游戏以管理员身份运行，请右键「以管理员身份运行」打开工具箱。".into()
            } else {
                format!("无法打开目标进程（Win32={}）。", err)
            });
        }
        let result = (|| -> Result<(), String> {
            let target32 = is_target_32bit(h)
                .ok_or_else(|| "无法判断游戏进程的位数。".to_string())?;
            let dll_path = if target32 { dll86 } else { dll64 };
            if dll_path.is_empty() || !std::path::Path::new(dll_path).exists() {
                return Err("注入模块文件缺失（可能被杀毒软件误删）。".into());
            }
            let k32 = get_module_base(pid, "kernel32.dll");
            if k32 == 0 {
                return Err("无法定位目标进程的 kernel32.dll（可能权限不足或受保护进程）。".into());
            }
            let load_lib = resolve_remote_export(h, k32, "LoadLibraryW");
            if load_lib == 0 {
                return Err("无法解析目标进程的 LoadLibraryW 地址。".into());
            }

            let mut bytes: Vec<u8> = Vec::new();
            for u in dll_path.encode_utf16() {
                bytes.extend_from_slice(&u.to_le_bytes());
            }
            bytes.extend_from_slice(&[0, 0]);

            let mem = native::VirtualAllocEx(
                h,
                std::ptr::null_mut(),
                bytes.len(),
                native::MEM_COMMIT | native::MEM_RESERVE,
                native::PAGE_READWRITE,
            );
            if mem.is_null() {
                return Err(format!(
                    "目标进程内存分配失败（Win32={}）。",
                    native::GetLastError()
                ));
            }
            let inner = (|| -> Result<(), String> {
                if native::WriteProcessMemory(
                    h,
                    mem,
                    bytes.as_ptr() as *const c_void,
                    bytes.len(),
                    std::ptr::null_mut(),
                ) == 0
                {
                    return Err(format!(
                        "写入目标进程内存失败（Win32={}）。",
                        native::GetLastError()
                    ));
                }
                let th = native::CreateRemoteThread(
                    h,
                    std::ptr::null_mut(),
                    0,
                    load_lib as *mut c_void,
                    mem,
                    0,
                    std::ptr::null_mut(),
                );
                if th.is_null() {
                    return Err(format!(
                        "创建远程线程失败（Win32={}）。可能被反作弊或安全软件拦截。",
                        native::GetLastError()
                    ));
                }
                let mut res = Ok(());
                let w = native::WaitForSingleObject(th, 4000);
                if w != native::WAIT_OBJECT_0 {
                    res = Err("注入超时：LoadLibrary 未在 4 秒内返回。".to_string());
                } else {
                    let mut exit: u32 = 0;
                    if native::GetExitCodeThread(th, &mut exit) != 0 && exit == 0 {
                        res = Err(
                            "LoadLibraryW 在游戏进程内返回失败（DLL 可能被拦截或游戏位数不匹配）。"
                                .into(),
                        );
                    }
                }
                native::CloseHandle(th);
                res
            })();
            native::VirtualFreeEx(h, mem, 0, native::MEM_RELEASE);
            inner
        })();
        native::CloseHandle(h);
        result
    }
}

/// 把内嵌的锁帧 DLL 释放到 %LOCALAPPDATA%\GameToolbox\bin（内容一致就不重写）。
pub fn ensure_dll(x86: bool) -> Option<String> {
    let data = if x86 { DLL86 } else { DLL64 };
    let dir = store::bin_dir();
    let file: PathBuf = dir.join(if x86 { "gtlimiter_x86.dll" } else { "gtlimiter_x64.dll" });
    let need = match fs::read(&file) {
        Ok(old) => old != data,
        Err(_) => true,
    };
    if need {
        fs::create_dir_all(&dir).ok()?;
        fs::write(&file, data).ok()?;
    }
    Some(file.to_string_lossy().to_string())
}