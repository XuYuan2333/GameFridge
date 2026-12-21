using System.Runtime.InteropServices;

namespace GameFridge;

internal static class Native
{
    // ---- 进程权限位 ----
    public const uint PROCESS_SUSPEND_RESUME = 0x0800;
    public const uint PROCESS_SET_QUOTA = 0x0100;
    public const uint PROCESS_QUERY_INFORMATION = 0x0400;
    public const uint FRIDGE_ACCESS = PROCESS_SUSPEND_RESUME | PROCESS_SET_QUOTA | PROCESS_QUERY_INFORMATION;

    // ---- 窗口常量 ----
    public const int SW_MINIMIZE = 6;
    public const int SW_RESTORE = 9;
    private const uint GW_OWNER = 4;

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

    private delegate bool EnumWindowsProc(nint hWnd, nint lParam);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool EnumWindows(EnumWindowsProc callback, nint lParam);

    [DllImport("user32.dll", SetLastError = true)]
    public static extern uint GetWindowThreadProcessId(nint hWnd, out uint processId);

    [DllImport("user32.dll")]
    private static extern nint GetWindow(nint hWnd, uint cmd);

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

    /// <summary>列出所有"有主窗口的进程"（去重、按工作集降序）。</summary>
    public static List<(int Pid, string Name, string Title, long Ws)> ListWindowProcesses()
    {
        var map = new Dictionary<int, (string Name, string Title, long Ws)>();
        try
        {
            EnumWindows((h, _) =>
            {
                try
                {
                    if (GetWindow(h, GW_OWNER) != 0) return true;
                    if (!IsWindowVisible(h)) return true;
                    GetWindowThreadProcessId(h, out uint wpid);
                    int pid = (int)wpid;
                    if (pid <= 0 || pid == Environment.ProcessId) return true;
                    if (map.ContainsKey(pid)) return true;

                    using var p = System.Diagnostics.Process.GetProcessById(pid);
                    long ws = 0;
                    try { ws = p.WorkingSet64; } catch { }
                    map[pid] = (p.ProcessName, SafeTitle(h), ws);
                }
                catch { }
                return true;
            }, 0);
        }
        catch { }

        return map
            .Select(kv => (kv.Key, kv.Value.Name, kv.Value.Title, kv.Value.Ws))
            .OrderByDescending(x => x.Ws)
            .ToList();
    }

    private static string SafeTitle(nint hWnd)
    {
        try
        {
            var sb = new System.Text.StringBuilder(256);
            int len = GetWindowText(hWnd, sb, sb.Capacity);
            return len > 0 ? sb.ToString() : "";
        }
        catch { return ""; }
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetWindowText(nint hWnd, System.Text.StringBuilder text, int maxCount);
}
