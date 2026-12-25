using System.Runtime.InteropServices;
using System.Text;

namespace GameToolbox.Limiter;

/// <summary>
/// 把原生锁帧 DLL 注入目标游戏进程（CreateRemoteThread + LoadLibraryW）。
/// 目标进程内 kernel32.dll 的 LoadLibraryW 地址通过读取目标进程的 PE 导出表解析，
/// 32 位 / 64 位游戏都能处理（自动选 gtlimiter_x86.dll / gtlimiter_x64.dll）。
/// </summary>
internal static class Injector
{
    public static bool IsTarget32Bit(IntPtr hProc, out bool ok)
    {
        ok = false;
        try
        {
            if (LimiterNative.IsWow64Process(hProc, out bool wow))
            {
                ok = true;
                return wow;
            }
        }
        catch { }
        return !Environment.Is64BitProcess;
    }

    public static IntPtr GetModuleBase(int pid, string moduleName)
    {
        IntPtr snap = LimiterNative.CreateToolhelp32Snapshot(
            LimiterNative.TH32CS_SNAPMODULE | LimiterNative.TH32CS_SNAPMODULE32, pid);
        if (snap == LimiterNative.INVALID_HANDLE_VALUE)
        {
            snap = LimiterNative.CreateToolhelp32Snapshot(LimiterNative.TH32CS_SNAPMODULE, pid);
            if (snap == LimiterNative.INVALID_HANDLE_VALUE) return IntPtr.Zero;
        }
        try
        {
            var e = new LimiterNative.MODULEENTRY32W { dwSize = (uint)Marshal.SizeOf(typeof(LimiterNative.MODULEENTRY32W)) };
            if (LimiterNative.Module32FirstW(snap, ref e))
            {
                do
                {
                    if (string.Equals(e.szModule, moduleName, StringComparison.OrdinalIgnoreCase))
                        return e.modBaseAddr;
                } while (LimiterNative.Module32NextW(snap, ref e));
            }
        }
        catch { }
        finally { LimiterNative.CloseHandle(snap); }
        return IntPtr.Zero;
    }

    private static bool ReadMem(IntPtr hProc, long addr, byte[] buf, int size)
    {
        if (addr < 0x10000) return false;
        return LimiterNative.ReadProcessMemory(hProc, new IntPtr(addr), buf, new UIntPtr((uint)size), out _);
    }

    /// <summary>读目标进程模块的导出表，返回导出函数在目标进程里的绝对地址。</summary>
    public static IntPtr ResolveRemoteExport(IntPtr hProc, IntPtr moduleBase, string exportName)
    {
        try
        {
            long b = moduleBase.ToInt64();
            byte[] dos = new byte[0x40];
            if (!ReadMem(hProc, b, dos, dos.Length)) return IntPtr.Zero;
            if (dos[0] != 'M' || dos[1] != 'Z') return IntPtr.Zero;
            int peOff = BitConverter.ToInt32(dos, 0x3C);
            if (peOff <= 0 || peOff > 0x100000) return IntPtr.Zero;

            byte[] nt = new byte[24 + 0x7C];
            if (!ReadMem(hProc, b + peOff, nt, nt.Length)) return IntPtr.Zero;
            if (nt[0] != 'P' || nt[1] != 'E' || nt[2] != 0 || nt[3] != 0) return IntPtr.Zero;

            const int opt = 24;
            ushort magic = BitConverter.ToUInt16(nt, opt);
            int ddOff = magic == 0x20B ? opt + 0x70 : opt + 0x60;
            int exportRva = BitConverter.ToInt32(nt, ddOff);
            if (exportRva == 0) return IntPtr.Zero;

            byte[] exp = new byte[40];
            if (!ReadMem(hProc, b + exportRva, exp, exp.Length)) return IntPtr.Zero;
            int numNames = BitConverter.ToInt32(exp, 24);
            int rvaFunctions = BitConverter.ToInt32(exp, 28);
            int rvaNames = BitConverter.ToInt32(exp, 32);
            int rvaOrdinals = BitConverter.ToInt32(exp, 36);
            if (numNames <= 0 || numNames > 200000) return IntPtr.Zero;

            byte[] names = new byte[numNames * 4];
            if (!ReadMem(hProc, b + rvaNames, names, names.Length)) return IntPtr.Zero;

            byte[] str = new byte[64];
            for (int i = 0; i < numNames; i++)
            {
                int nameRva = BitConverter.ToInt32(names, i * 4);
                if (!ReadMem(hProc, b + nameRva, str, str.Length)) continue;
                if (!MatchName(str, exportName)) continue;

                byte[] ord = new byte[2];
                if (!ReadMem(hProc, b + rvaOrdinals + i * 2, ord, 2)) return IntPtr.Zero;
                int idx = BitConverter.ToUInt16(ord, 0);
                byte[] fn = new byte[4];
                if (!ReadMem(hProc, b + rvaFunctions + idx * 4, fn, 4)) return IntPtr.Zero;
                int fnRva = BitConverter.ToInt32(fn, 0);
                if (fnRva == 0) return IntPtr.Zero;
                return new IntPtr(b + fnRva);
            }
        }
        catch { }
        return IntPtr.Zero;
    }

    private static bool MatchName(byte[] buf, string name)
    {
        for (int i = 0; i < name.Length; i++)
        {
            if (i >= buf.Length) return false;
            if (buf[i] != (byte)name[i]) return false;
        }
        return name.Length < buf.Length && buf[name.Length] == 0;
    }

    /// <summary>注入 DLL（按目标进程位数自动选 64 位 / 32 位版本）。成功时返回 true；失败填 error。</summary>
    public static bool InjectDll(int pid, string dll64Path, string dll86Path, out string error)
    {
        error = "";
        IntPtr hProc = LimiterNative.OpenProcess(LimiterNative.INJECT_ACCESS, false, pid);
        if (hProc == IntPtr.Zero)
        {
            int err = Marshal.GetLastWin32Error();
            error = err == 5
                ? "无法打开游戏进程（拒绝访问）。若游戏以管理员身份运行，请右键「以管理员身份运行」打开工具箱。"
                : "无法打开游戏进程（Win32=" + err + "）。";
            return false;
        }

        try
        {
            bool target32 = IsTarget32Bit(hProc, out bool archOk);
            if (!archOk)
            {
                error = "无法判断游戏进程的位数。";
                return false;
            }
            if (!target32 && !Environment.Is64BitProcess)
            {
                error = "游戏是 64 位进程，请在 64 位 Windows 上运行工具箱。";
                return false;
            }

            string dllPath = target32 ? dll86Path : dll64Path;
            if (dllPath.Length == 0 || !File.Exists(dllPath))
            {
                error = "锁帧引擎文件缺失（可能被杀毒软件误删）。";
                return false;
            }

            IntPtr k32 = GetModuleBase(pid, "kernel32.dll");
            if (k32 == IntPtr.Zero)
            {
                error = "无法定位目标进程的 kernel32.dll（可能权限不足或受保护进程）。";
                return false;
            }
            IntPtr loadLib = ResolveRemoteExport(hProc, k32, "LoadLibraryW");
            if (loadLib == IntPtr.Zero)
            {
                error = "无法解析目标进程的 LoadLibraryW 地址。";
                return false;
            }

            byte[] bytes = Encoding.Unicode.GetBytes(dllPath + "\0");
            IntPtr mem = LimiterNative.VirtualAllocEx(hProc, IntPtr.Zero, new UIntPtr((uint)bytes.Length),
                LimiterNative.MEM_COMMIT | LimiterNative.MEM_RESERVE, LimiterNative.PAGE_READWRITE);
            if (mem == IntPtr.Zero)
            {
                error = "目标进程内存分配失败（Win32=" + Marshal.GetLastWin32Error() + "）。";
                return false;
            }

            try
            {
                if (!LimiterNative.WriteProcessMemory(hProc, mem, bytes, new UIntPtr((uint)bytes.Length), out _))
                {
                    error = "写入目标进程内存失败（Win32=" + Marshal.GetLastWin32Error() + "）。";
                    return false;
                }

                IntPtr th = LimiterNative.CreateRemoteThread(hProc, IntPtr.Zero, UIntPtr.Zero, loadLib, mem, 0, out _);
                if (th == IntPtr.Zero)
                {
                    error = "创建远程线程失败（Win32=" + Marshal.GetLastWin32Error() + "）。可能被反作弊或安全软件拦截。";
                    return false;
                }
                try
                {
                    uint w = LimiterNative.WaitForSingleObject(th, 4000);
                    if (w != 0)
                    {
                        error = "注入超时：LoadLibrary 未在 4 秒内返回。";
                        return false;
                    }
                    LimiterNative.GetExitCodeThread(th, out IntPtr exit);
                    if (exit == IntPtr.Zero)
                    {
                        error = "LoadLibraryW 在游戏进程内返回失败（DLL 可能被拦截或游戏位数不匹配）。";
                        return false;
                    }
                }
                finally { LimiterNative.CloseHandle(th); }
            }
            finally
            {
                LimiterNative.VirtualFreeEx(hProc, mem, UIntPtr.Zero, LimiterNative.MEM_RELEASE);
            }
            return true;
        }
        finally { LimiterNative.CloseHandle(hProc); }
    }
}