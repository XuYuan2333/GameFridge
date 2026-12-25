using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

namespace GameToolbox;

/// <summary>扫描得到的一个"可冻结的窗口进程"。</summary>
internal sealed class WindowEntry
{
    public int Pid { get; set; }
    public string Name { get; set; } = "";
    public string Title { get; set; } = "";
    public string ExePath { get; set; } = "";
    public long Ws { get; set; }
    public bool Fullscreen { get; set; }
    public bool IsForeground { get; set; }
    public int Area { get; set; }
}

internal static class Native
{
    // ---- 进程权限位 ----
    public const uint PROCESS_SUSPEND_RESUME = 0x0800;
    public const uint PROCESS_SET_QUOTA = 0x0100;
    public const uint PROCESS_QUERY_INFORMATION = 0x0400;
    public const uint PROCESS_QUERY_LIMITED_INFORMATION = 0x1000;
    public const uint FRIDGE_ACCESS = PROCESS_SUSPEND_RESUME | PROCESS_SET_QUOTA | PROCESS_QUERY_INFORMATION;

    // ---- 窗口常量 ----
    public const int SW_MINIMIZE = 6;
    public const int SW_RESTORE = 9;
    private const uint GW_OWNER = 4;
    private const int GWL_EXSTYLE = -20;
    private const int WS_EX_TOOLWINDOW = 0x00000080;
    private const int DWMWA_CLOAKED = 14;
    private const uint MONITOR_DEFAULTTONEAREST = 2;

    [DllImport("ntdll.dll")]
    public static extern int NtSuspendProcess(nint processHandle);

    [DllImport("ntdll.dll")]
    public static extern int NtResumeProcess(nint processHandle);

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern nint OpenProcess(uint desiredAccess, [MarshalAs(UnmanagedType.Bool)] bool inheritHandle, int processId);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool CloseHandle(nint handle);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool K32EmptyWorkingSet(nint processHandle);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool QueryFullProcessImageName(nint hProcess, int flags, StringBuilder exeName, ref int size);

    /// <summary>拿进程的 exe 完整路径（跨 32/64 位都能取，权限要求比 MainModule 低）。</summary>
    public static string? GetExecutablePath(int pid)
    {
        if (pid <= 0) return null;
        nint handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid);
        if (handle == 0) return null;
        try
        {
            var buffer = new StringBuilder(1024);
            int size = buffer.Capacity;
            if (!QueryFullProcessImageName(handle, 0, buffer, ref size)) return null;
            if (size <= 0) return null;
            return buffer.ToString(0, Math.Min(size, buffer.Length));
        }
        catch { return null; }
        finally { CloseHandle(handle); }
    }

    private delegate bool EnumWindowsProc(nint hWnd, nint lParam);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool EnumWindows(EnumWindowsProc callback, nint lParam);

    [DllImport("user32.dll", SetLastError = true)]
    public static extern uint GetWindowThreadProcessId(nint hWnd, out uint processId);

    [DllImport("user32.dll")]
    private static extern nint GetWindow(nint hWnd, uint cmd);

    [DllImport("user32.dll")]
    private static extern int GetWindowLong(nint hWnd, int nIndex);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetWindowRect(nint hWnd, out RECT lpRect);

    [DllImport("user32.dll")]
    private static extern nint MonitorFromWindow(nint hwnd, uint dwFlags);

    [DllImport("user32.dll", CharSet = CharSet.Auto)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetMonitorInfo(nint hMonitor, ref MONITORINFO lpmi);

    [DllImport("dwmapi.dll")]
    private static extern int DwmGetWindowAttribute(nint hwnd, int dwAttribute, out int pvAttribute, int cbAttribute);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool IsWindowVisible(nint hWnd);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool IsIconic(nint hWnd);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool IsWindow(nint hWnd);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool ShowWindowAsync(nint hWnd, int nCmdShow);

    [DllImport("user32.dll")]
    public static extern nint GetForegroundWindow();

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool SetForegroundWindow(nint hWnd);

    [StructLayout(LayoutKind.Sequential)]
    private struct RECT
    {
        public int Left, Top, Right, Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MONITORINFO
    {
        public int cbSize;
        public RECT rcMonitor;
        public RECT rcWork;
        public uint dwFlags;
    }

    /// <summary>找该进程的主窗口：无 owner、可见或已最小化、取第一个命中。</summary>
    public static nint FindMainWindow(int pid)
    {
        nint bestVisible = 0;
        nint bestAny = 0;
        try
        {
            EnumWindows((h, _) =>
            {
                GetWindowThreadProcessId(h, out uint wpid);
                if ((int)wpid != pid) return true;
                if (GetWindow(h, GW_OWNER) != 0) return true;
                if (IsWindowVisible(h) || IsIconic(h))
                {
                    if (bestVisible == 0) bestVisible = h;
                }
                if (bestAny == 0) bestAny = h;
                return bestVisible == 0;
            }, 0);
        }
        catch { }
        return bestVisible != 0 ? bestVisible : bestAny;
    }

    private static string SafeTitle(nint hWnd)
    {
        try
        {
            var sb = new StringBuilder(256);
            int len = GetWindowText(hWnd, sb, sb.Capacity);
            return len > 0 ? sb.ToString() : "";
        }
        catch { return ""; }
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetWindowText(nint hWnd, StringBuilder text, int maxCount);

    private static bool IsCloaked(nint h)
    {
        try { return DwmGetWindowAttribute(h, DWMWA_CLOAKED, out int cloaked, 4) == 0 && cloaked != 0; }
        catch { return false; }
    }

    private static bool IsFullscreen(nint h, RECT r)
    {
        try
        {
            nint mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
            if (mon == 0) return false;
            var mi = new MONITORINFO { cbSize = Marshal.SizeOf(typeof(MONITORINFO)) };
            if (!GetMonitorInfo(mon, ref mi)) return false;
            return r.Left <= mi.rcMonitor.Left + 2 && r.Top <= mi.rcMonitor.Top + 2 &&
                   r.Right >= mi.rcMonitor.Right - 2 && r.Bottom >= mi.rcMonitor.Bottom - 2;
        }
        catch { return false; }
    }

    /// <summary>
    /// 扫描"可冻结的窗口进程"：有可见顶层窗口、非工具窗、非隐藏（cloaked）、非最小化、
    /// 有标题、不在 Windows 系统目录、不在排除名单里。每个 PID 只保留一个主窗口。
    /// 返回按「前台 → 全屏 → 内存大」排序。
    /// </summary>
    public static List<WindowEntry> ScanGameWindows(HashSet<string> hiddenNames)
    {
        var map = new Dictionary<int, WindowEntry>();
        int fgPid = 0;
        try
        {
            nint fg = GetForegroundWindow();
            if (fg != 0)
            {
                uint fgp;
                GetWindowThreadProcessId(fg, out fgp);
                fgPid = (int)fgp;
            }
        }
        catch { }
        int selfPid = Process.GetCurrentProcess().Id;

        try
        {
            EnumWindows((h, _) =>
            {
                try
                {
                    if (!IsWindowVisible(h)) return true;
                    if (IsIconic(h)) return true;
                    if (GetWindow(h, GW_OWNER) != 0) return true;
                    if ((GetWindowLong(h, GWL_EXSTYLE) & WS_EX_TOOLWINDOW) != 0) return true;
                    if (IsCloaked(h)) return true;
                    if (!GetWindowRect(h, out RECT r)) return true;

                    int w = r.Right - r.Left;
                    int hgt = r.Bottom - r.Top;
                    if (w < 160 || hgt < 90) return true;

                    GetWindowThreadProcessId(h, out uint pidRaw);
                    int pid = (int)pidRaw;
                    if (pid <= 0 || pid == selfPid) return true;

                    int area = w * hgt;
                    bool isFgPid = pid == fgPid;

                    if (map.TryGetValue(pid, out WindowEntry existing))
                    {
                        if (area > existing.Area)
                        {
                            existing.Area = area;
                            existing.Title = SafeTitle(h);
                            existing.Fullscreen = IsFullscreen(h, r);
                        }
                        if (isFgPid) existing.IsForeground = true;
                        return true;
                    }

                    string title = SafeTitle(h);
                    if (string.IsNullOrWhiteSpace(title)) return true;

                    string name = "";
                    long ws = 0;
                    try
                    {
                        using (var proc = Process.GetProcessById(pid))
                        {
                            name = proc.ProcessName;
                            try { ws = proc.WorkingSet64; } catch { }
                        }
                    }
                    catch { return true; }

                    if (string.IsNullOrEmpty(name)) return true;
                    if (Fridge.IsProtected(name) || hiddenNames.Contains(name)) return true;

                    string path = "";
                    try { path = GetExecutablePath(pid) ?? ""; } catch { }
                    if (path.IndexOf("\\windows\\", StringComparison.OrdinalIgnoreCase) >= 0) return true;

                    map[pid] = new WindowEntry
                    {
                        Pid = pid,
                        Name = name,
                        Title = title,
                        ExePath = path,
                        Ws = ws,
                        Area = area,
                        Fullscreen = IsFullscreen(h, r),
                        IsForeground = isFgPid
                    };
                }
                catch { }
                return true;
            }, 0);
        }
        catch { }

        return map.Values
            .OrderByDescending(e => e.IsForeground)
            .ThenByDescending(e => e.Fullscreen)
            .ThenByDescending(e => e.Ws)
            .ToList();
    }
}