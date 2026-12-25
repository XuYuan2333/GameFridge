using System.Collections.Generic;
using System.Linq;
using System.IO;
using System.Diagnostics;

namespace GameToolbox;

internal static class Fridge
{
    private static readonly HashSet<string> ProtectedProcessNames = new(StringComparer.OrdinalIgnoreCase)
    {
        "system", "idle", "registry", "smss", "csrss", "wininit", "winlogon", "services", "lsass",
        "svchost", "dwm", "explorer", "fontdrvhost", "sihost", "taskhostw", "ctfmon",
        "conhost", "gamefridge"
    };

    private static readonly string[] AntiCheatHints =
    {
        "easyanticheat", "start_protected_game", "battleye", "beservice",
        "vgk.sys", "vgc.exe", "anticheatexpert", "sguard", "ace-guard", "ace-base", "ace-ssc",
        "eaaaticheat", "eaaanticheat", "randgrid.sys", "denuvoanticheat",
        "nprotect", "gameguard", "xigncode", "wellbia"
    };

    public static bool IsProtected(string processName) => ProtectedProcessNames.Contains(processName);

    /// <summary>粗筛：扫目标 exe 所在目录（2 层）的文件名，命中反作弊特征就返回名字。</summary>
    public static string? DetectAntiCheat(int pid)
    {
        string? exeDir = null;
        try
        {
            using var p = Process.GetProcessById(pid);
            exeDir = Path.GetDirectoryName(p.MainModule?.FileName ?? "");
        }
        catch { return null; }
        if (string.IsNullOrEmpty(exeDir) || !Directory.Exists(exeDir)) return null;

        try
        {
            foreach (var file in EnumerateShallow(exeDir, 2))
            {
                string name = Path.GetFileName(file).ToLowerInvariant();
                foreach (var hint in AntiCheatHints)
                {
                    if (name.IndexOf(hint, StringComparison.Ordinal) >= 0) return name;
                }
            }
        }
        catch { }
        return null;
    }

    private static IEnumerable<string> EnumerateShallow(string root, int maxDepth)
    {
        var queue = new Queue<(string Dir, int Depth)>();
        queue.Enqueue((root, 0));
        while (queue.Count > 0)
        {
            var (dir, depth) = queue.Dequeue();
            string[] files;
            try { files = Directory.GetFiles(dir); } catch { continue; }
            foreach (var f in files) yield return f;
            if (depth >= maxDepth) continue;
            string[] subs;
            try { subs = Directory.GetDirectories(dir); } catch { continue; }
            foreach (var s in subs)
            {
                var leaf = Path.GetFileName(s);
                if (leaf.Equals("archive", StringComparison.OrdinalIgnoreCase) ||
                    leaf.Equals("paks", StringComparison.OrdinalIgnoreCase) ||
                    leaf.Equals("shaders", StringComparison.OrdinalIgnoreCase) ||
                    leaf.Equals("movies", StringComparison.OrdinalIgnoreCase)) continue;
                queue.Enqueue((s, depth + 1));
            }
        }
    }

    /// <summary>所有线程都处于 Wait/Suspended 才算真正冻结。</summary>
    public static bool IsEffectivelySuspended(int pid)
    {
        try
        {
            using var p = Process.GetProcessById(pid);
            if (p.HasExited) return false;
            int total = 0, suspended = 0;
            foreach (ProcessThread t in p.Threads)
            {
                total++;
                try
                {
                    if (t.ThreadState == System.Diagnostics.ThreadState.Wait &&
                        t.WaitReason == ThreadWaitReason.Suspended) suspended++;
                }
                catch { }
            }
            return total > 0 && suspended == total;
        }
        catch { return false; }
    }

    public static FrozenRecord Freeze(int pid, bool mute, bool minimize, bool trim, bool force,
        out string message)
    {
        using var proc = Process.GetProcessById(pid);
        string procName = proc.ProcessName;

        if (IsProtected(procName))
            throw new InvalidOperationException($"安全保护：拒绝冻结系统进程 {procName}。");

        if (!force)
        {
            var hit = DetectAntiCheat(pid);
            if (hit is not null)
                throw new InvalidOperationException($"检测到反作弊特征（{hit}），已拒绝冻结以防掉线或封号。确认是单人模式可加 --force。");
        }

        long startTicks = 0;
        try { startTicks = proc.StartTime.ToUniversalTime().Ticks; } catch { }

        long wsBefore = 0;
        try { wsBefore = proc.WorkingSet64; } catch { }

        var details = new List<string>();

        // 1) 先静音：挂起瞬间声卡缓冲里还有残留，不静音会"滋"一下
        bool mutedByFridge = false;
        bool wasMutedBefore = false;
        if (mute)
        {
            try { mutedByFridge = AudioMute.TrySetMuted(pid, true, out wasMutedBefore); } catch { }
            if (mutedByFridge && !wasMutedBefore) details.Add("已静音");
        }

        // 2) 先最小化：进程还活着时窗口才会正常响应
        if (minimize)
        {
            try
            {
                nint hwnd = Native.FindMainWindow(pid);
                if (hwnd != 0 && Native.IsWindow(hwnd) && !Native.IsIconic(hwnd))
                {
                    Native.ShowWindowAsync(hwnd, Native.SW_MINIMIZE);
                    Thread.Sleep(50);
                }
            }
            catch { }
        }

        // 3) 打开句柄（拿不到 SET_QUOTA 就只申请挂起权限，放弃 trim）
        bool canTrim = trim;
        nint handle = Native.OpenProcess(Native.FRIDGE_ACCESS, false, pid);
        if (handle == 0)
        {
            canTrim = false;
            handle = Native.OpenProcess(Native.PROCESS_SUSPEND_RESUME, false, pid);
        }
        if (handle == 0)
        {
            if (mutedByFridge && !wasMutedBefore) { try { AudioMute.TrySetMuted(pid, false, out _); } catch { } }
            throw new InvalidOperationException($"无法获取进程句柄（Win32={System.Runtime.InteropServices.Marshal.GetLastWin32Error()}），可能需要管理员权限。");
        }

        int releasedMb = 0;
        try
        {
            // 4) 挂起全部线程
            int status = Native.NtSuspendProcess(handle);
            if (status < 0)
            {
                if (mutedByFridge && !wasMutedBefore) { try { AudioMute.TrySetMuted(pid, false, out _); } catch { } }
                throw new InvalidOperationException($"挂起失败（NTSTATUS=0x{status:X8}），可能需要管理员权限。");
            }
            details.Add("线程已挂起");

            // 5) 回收工作集（必须在挂起之后，否则进程立刻把页踩回来）
            if (canTrim && Native.K32EmptyWorkingSet(handle))
            {
                try
                {
                    proc.Refresh();
                    long wsAfter = proc.WorkingSet64;
                    if (wsBefore > wsAfter)
                        releasedMb = (int)Math.Round((wsBefore - wsAfter) / (1024.0 * 1024.0));
                }
                catch { }
                if (releasedMb >= 10) details.Add($"释放 {releasedMb} MB");
            }
        }
        finally
        {
            Native.CloseHandle(handle);
        }

        var record = new FrozenRecord
        {
            Pid = pid,
            ProcessName = procName,
            DisplayName = SafeTitle(pid),
            StartTicksUtc = startTicks,
            WasMutedBefore = wasMutedBefore,
            MutedByFridge = mutedByFridge,
            ReleasedRamMb = releasedMb,
            FrozenAtUtc = DateTime.UtcNow,
            ExePath = Native.GetExecutablePath(pid) ?? ""
        };

        // 单槽语义：同一时刻只保留一个冻结记录
        Store.Save(new List<FrozenRecord> { record });

        message = $"已冻结「{record.DisplayName}」(PID {pid})：{string.Join(" · ", details)}";
        return record;
    }

    /// <summary>解冻单个进程。返回是否成功恢复。</summary>
    public static bool Thaw(FrozenRecord record, bool restoreWindow = true)
    {
        bool ok = false;
        try
        {
            using var proc = Process.GetProcessById(record.Pid);
            if (!string.Equals(proc.ProcessName, record.ProcessName, StringComparison.OrdinalIgnoreCase))
                return false;

            nint handle = Native.OpenProcess(Native.PROCESS_SUSPEND_RESUME, false, record.Pid);
            if (handle == 0) return false;

            try
            {
                // NtSuspendProcess 是引用计数的：被叠加过几次就要解几次
                for (int attempt = 0; attempt < 8; attempt++)
                {
                    if (Native.NtResumeProcess(handle) < 0) break;
                    ok = true;
                    if (!IsEffectivelySuspended(record.Pid)) break;
                    Thread.Sleep(15);
                }
            }
            finally { Native.CloseHandle(handle); }

            // 完成后二次确认，避免"报成功但实际上还挂着"
            if (ok && IsEffectivelySuspended(record.Pid)) ok = false;
        }
        catch { return false; }

        if (!ok) return false;

        if (record.MutedByFridge && !record.WasMutedBefore)
        {
            try { AudioMute.TrySetMuted(record.Pid, false, out _); } catch { }
        }

        if (restoreWindow) _ = RestoreWindowAsync(record.Pid);

        var list = Store.Prune(Store.Load());
        list.RemoveAll(x => x.Pid == record.Pid);
        Store.Save(list);
        return true;
    }

    private static async Task RestoreWindowAsync(int pid)
    {
        try
        {
            await Task.Delay(120).ConfigureAwait(false);
            nint hwnd = Native.FindMainWindow(pid);
            if (hwnd == 0 || !Native.IsWindow(hwnd)) return;
            if (Native.IsIconic(hwnd))
            {
                Native.ShowWindowAsync(hwnd, Native.SW_RESTORE);
                await Task.Delay(80).ConfigureAwait(false);
            }
            Native.SetForegroundWindow(hwnd);
        }
        catch { }
    }

    public static int ThawAll()
    {
        var list = Store.Prune(Store.Load());
        int resumed = 0;
        foreach (var rec in list)
        {
            if (Thaw(rec)) resumed++;
        }
        // 兜底：把还留在文件里的（恢复失败的）记录保留，其余清空
        var remaining = Store.Prune(Store.Load()).Where(r => IsEffectivelySuspended(r.Pid)).ToList();
        Store.Save(remaining);
        return resumed;
    }

    private static string SafeTitle(int pid)
    {
        try
        {
            using var p = Process.GetProcessById(pid);
            var t = p.MainWindowTitle;
            return string.IsNullOrWhiteSpace(t) ? p.ProcessName : t;
        }
        catch { return pid.ToString(); }
    }
}
