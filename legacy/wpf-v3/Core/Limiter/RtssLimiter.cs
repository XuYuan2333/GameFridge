using System.Runtime.InteropServices;
using Microsoft.Win32;

namespace GameToolbox.Limiter;

/// <summary>
/// RTSS（RivaTuner Statistics Server）后端：与 Handheld Companion 相同的做法，
/// 通过 RTSSHooks64.dll 的导出函数修改 RTSS 全局配置的 FramerateLimit。
/// 需要机器上已安装 RTSS；RTSS 必须早于游戏启动才能挂接到游戏。
/// </summary>
internal static class RtssLimiter
{
    public static string? InstallDir { get; private set; }
    public static string VersionText { get; private set; } = "";

    public static bool Installed => InstallDir != null;
    public static bool Running
    {
        get
        {
            try { return Process.GetProcessesByName("RTSS").Length > 0; }
            catch { return false; }
        }
    }

    /// <summary>当前运行中的 RTSS 进程启动时间；未运行时返回 null。</summary>
    public static DateTime? RtssStartTime
    {
        get
        {
            try
            {
                var ps = Process.GetProcessesByName("RTSS");
                if (ps.Length == 0) return null;
                try { return ps[0].StartTime; }
                finally { foreach (var p in ps) p.Dispose(); }
            }
            catch { return null; }
        }
    }

    static RtssLimiter()
    {
        Detect();
    }

    public static void Detect()
    {
        InstallDir = null;
        VersionText = "";
        var candidates = new List<string>();
        try
        {
            using (var k = Registry.LocalMachine.OpenSubKey(@"SOFTWARE\WOW6432Node\Unwinder\RTSS"))
                if (k?.GetValue("InstallDir") is string s1 && s1.Length > 0) candidates.Add(s1);
            using (var k = Registry.LocalMachine.OpenSubKey(@"SOFTWARE\Unwinder\RTSS"))
                if (k?.GetValue("InstallDir") is string s2 && s2.Length > 0) candidates.Add(s2);
        }
        catch { }
        try
        {
            candidates.Add(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86),
                "RivaTuner Statistics Server"));
            candidates.Add(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
                "RivaTuner Statistics Server"));
        }
        catch { }

        foreach (var dir in candidates)
        {
            try
            {
                if (string.IsNullOrEmpty(dir)) continue;
                string exe = Path.Combine(dir, "RTSS.exe");
                string hook = Path.Combine(dir, "RTSSHooks64.dll");
                if (!File.Exists(exe) || !File.Exists(hook)) continue;
                InstallDir = dir;
                try { VersionText = FileVersionInfo.GetVersionInfo(exe).ProductVersion ?? ""; } catch { }
                return;
            }
            catch { }
        }
    }

    // ---------------- 导出函数 ----------------

    [UnmanagedFunctionPointer(CallingConvention.StdCall, CharSet = CharSet.Ansi)]
    private delegate void LoadProfileFn(string profile);
    [UnmanagedFunctionPointer(CallingConvention.StdCall, CharSet = CharSet.Ansi)]
    private delegate void SaveProfileFn(string profile);
    [UnmanagedFunctionPointer(CallingConvention.StdCall, CharSet = CharSet.Ansi)]
    private delegate bool GetProfilePropertyFn(string name, IntPtr value, uint size);
    [UnmanagedFunctionPointer(CallingConvention.StdCall, CharSet = CharSet.Ansi)]
    private delegate bool SetProfilePropertyFn(string name, IntPtr value, uint size);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)]
    private delegate void UpdateProfilesFn();

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern IntPtr LoadLibraryW(string path);
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Ansi)]
    private static extern IntPtr GetProcAddress(IntPtr module, string name);

    private static IntPtr _dll = IntPtr.Zero;
    private static LoadProfileFn? _loadProfile;
    private static SaveProfileFn? _saveProfile;
    private static GetProfilePropertyFn? _getProp;
    private static SetProfilePropertyFn? _setProp;
    private static UpdateProfilesFn? _updateProfiles;

    private static bool EnsureApi(out string error)
    {
        error = "";
        if (_dll != IntPtr.Zero) return true;
        Detect();
        if (InstallDir == null)
        {
            error = "未检测到 RTSS（RivaTuner Statistics Server）。";
            return false;
        }

        string dllPath = Path.Combine(InstallDir, "RTSSHooks64.dll");
        IntPtr h = LoadLibraryW(dllPath);
        if (h == IntPtr.Zero)
        {
            error = "加载 RTSSHooks64.dll 失败（Win32=" + Marshal.GetLastWin32Error() + "）。";
            return false;
        }

        try
        {
            _loadProfile = Bind<LoadProfileFn>(h, "LoadProfile");
            _saveProfile = Bind<SaveProfileFn>(h, "SaveProfile");
            _getProp = Bind<GetProfilePropertyFn>(h, "GetProfileProperty");
            _setProp = Bind<SetProfilePropertyFn>(h, "SetProfileProperty");
            _updateProfiles = Bind<UpdateProfilesFn>(h, "UpdateProfiles");
            if (_loadProfile == null || _saveProfile == null || _getProp == null || _setProp == null || _updateProfiles == null)
            {
                error = "RTSS 版本不兼容（缺少需要的配置接口）。";
                return false;
            }
            _dll = h;
            return true;
        }
        catch (Exception ex)
        {
            error = "加载 RTSS 接口异常：" + ex.Message;
            return false;
        }
    }

    private static T? Bind<T>(IntPtr dll, string name) where T : Delegate
    {
        IntPtr p = GetProcAddress(dll, name);
        if (p == IntPtr.Zero) return null;
        return Marshal.GetDelegateForFunctionPointer<T>(p);
    }

    public static bool EnsureRunning(out string error)
    {
        error = "";
        if (Running) return true;
        Detect();
        if (InstallDir == null)
        {
            error = "未检测到 RTSS（RivaTuner Statistics Server），请先安装，或把引擎切换为「内置引擎」。";
            return false;
        }
        try
        {
            var psi = new ProcessStartInfo(Path.Combine(InstallDir, "RTSS.exe"))
            {
                WorkingDirectory = InstallDir,
                UseShellExecute = false,
                WindowStyle = ProcessWindowStyle.Minimized
            };
            Process.Start(psi);
        }
        catch (Exception ex)
        {
            error = "启动 RTSS 失败：" + ex.Message;
            return false;
        }
        for (int i = 0; i < 50; i++)
        {
            Thread.Sleep(100);
            if (Running) break;
        }
        if (!Running)
        {
            error = "已尝试启动 RTSS，但没有等到它的进程出现。";
            return false;
        }
        Thread.Sleep(400);
        return true;
    }

    /// <summary>把 RTSS 全局配置的帧率上限设为 fps（0 = 关闭）。</summary>
    public static bool Apply(int fps, out string error)
    {
        error = "";
        if (!EnsureRunning(out error)) return false;
        if (!EnsureApi(out error)) return false;
        try
        {
            _loadProfile!("");
            IntPtr buf = Marshal.AllocHGlobal(4);
            try
            {
                if (!_getProp!("FramerateLimit", buf, 4))
                {
                    error = "RTSS 没有返回 FramerateLimit 属性，可能版本不兼容。";
                    return false;
                }
                Marshal.WriteInt32(buf, Math.Max(0, fps));
                if (!_setProp!("FramerateLimit", buf, 4))
                {
                    error = "RTSS 拒绝写入 FramerateLimit。";
                    return false;
                }
            }
            finally { Marshal.FreeHGlobal(buf); }

            _saveProfile!("");
            _updateProfiles!();
            return true;
        }
        catch (Exception ex)
        {
            error = "调用 RTSS 接口异常：" + ex.Message;
            return false;
        }
    }

    public static bool TryGetGlobalLimit(out int fps)
    {
        fps = 0;
        if (!Running) return false;
        if (!EnsureApi(out _)) return false;
        try
        {
            _loadProfile!("");
            IntPtr buf = Marshal.AllocHGlobal(4);
            try
            {
                if (!_getProp!("FramerateLimit", buf, 4)) return false;
                fps = Marshal.ReadInt32(buf);
                return true;
            }
            finally { Marshal.FreeHGlobal(buf); }
        }
        catch { return false; }
    }
}