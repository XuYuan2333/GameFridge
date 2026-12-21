using System.Diagnostics;
using System.Text;

namespace GameFridge;

internal static class Program
{
    private static readonly HashSet<string> ConsoleLike = new(StringComparer.OrdinalIgnoreCase)
    {
        "cmd", "powershell", "pwsh", "conhost", "windowsterminal", "wt", "openconsole",
        "gamefridge", "bash", "wsl", "mintty", "alacritty", "wezterm-gui"
    };

    private static int Main(string[] args)
    {
        try { Console.OutputEncoding = Encoding.UTF8; } catch { }

        string cmd = args.Length > 0 ? args[0].Trim().TrimStart('-', '/').ToLowerInvariant() : "";
        var rest = args.Skip(1).ToList();

        bool noMute = rest.RemoveAll(x => x.Equals("--no-mute", StringComparison.OrdinalIgnoreCase)) > 0;
        bool noMinimize = rest.RemoveAll(x => x.Equals("--no-minimize", StringComparison.OrdinalIgnoreCase)) > 0;
        bool noTrim = rest.RemoveAll(x => x.Equals("--no-trim", StringComparison.OrdinalIgnoreCase)) > 0;
        bool force = rest.RemoveAll(x => x.Equals("--force", StringComparison.OrdinalIgnoreCase)) > 0;

        int pid = 0;
        foreach (var token in rest)
        {
            if (int.TryParse(token, out int parsed) && parsed > 0) { pid = parsed; break; }
        }

        bool interactive = args.Length == 0 && !Console.IsInputRedirected;

        try
        {
            switch (cmd)
            {
                case "":
                case "toggle":
                    return RunToggle(noMute, noMinimize, noTrim, force, interactive);

                case "freeze":
                case "f":
                    return RunFreeze(pid, noMute, noMinimize, noTrim, force);

                case "thaw":
                case "resume":
                case "t":
                    return RunThaw(pid);

                case "list":
                case "ls":
                    return RunList();

                case "status":
                    return RunStatus();

                case "help":
                case "h":
                case "?":
                    PrintHelp();
                    return 0;

                default:
                    Console.Error.WriteLine($"未知命令：{cmd}");
                    PrintHelp();
                    return 2;
            }
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine("错误：" + ex.Message);
            return 1;
        }
        finally
        {
            if (interactive)
            {
                Console.WriteLine();
                Console.Write("按任意键退出…");
                try { Console.ReadKey(true); } catch { }
            }
        }
    }

    private static int RunToggle(bool noMute, bool noMinimize, bool noTrim, bool force, bool interactive)
    {
        var frozen = Store.Prune(Store.Load());
        if (frozen.Count > 0)
        {
            int n = Fridge.ThawAll();
            Console.WriteLine(n > 0 ? $"已解冻恢复 {n} 个进程。" : "解冻失败：进程可能已退出或需要管理员权限。");
            return n > 0 ? 0 : 1;
        }

        int pid = ResolveTargetPid();
        if (pid <= 0)
        {
            Console.WriteLine("没有找到可冻结的游戏进程，请用 GameFridge list 查看候选后指定 PID。");
            return 1;
        }
        return RunFreeze(pid, noMute, noMinimize, noTrim, force);
    }

    private static int RunFreeze(int pid, bool noMute, bool noMinimize, bool noTrim, bool force)
    {
        if (pid <= 0) pid = ResolveTargetPid();
        if (pid <= 0)
        {
            Console.WriteLine("请指定 PID，或用 GameFridge list 查看候选。");
            return 1;
        }

        // 已冻结 → 再次执行等于解冻
        var existing = Store.Prune(Store.Load()).FirstOrDefault(x => x.Pid == pid);
        if (existing is not null)
        {
            bool ok = Fridge.Thaw(existing);
            Console.WriteLine(ok ? $"已解冻「{existing.DisplayName}」。" : "解冻失败。");
            return ok ? 0 : 1;
        }

        try
        {
            Fridge.Freeze(pid, !noMute, !noMinimize, !noTrim, force, out string message);
            Console.WriteLine(message);
            return 0;
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine("冻结失败：" + ex.Message);
            return 1;
        }
    }

    private static int RunThaw(int pid)
    {
        var list = Store.Prune(Store.Load());
        if (pid <= 0)
        {
            int n = Fridge.ThawAll();
            Console.WriteLine(n > 0 ? $"已解冻恢复 {n} 个进程。" : "当前没有可解冻的进程。");
            return n > 0 ? 0 : 1;
        }

        var rec = list.FirstOrDefault(x => x.Pid == pid);
        if (rec is null)
        {
            Console.Error.WriteLine($"PID {pid} 不在冻结清单里。");
            return 1;
        }
        bool ok2 = Fridge.Thaw(rec);
        Console.WriteLine(ok2 ? $"已解冻「{rec.DisplayName}」。" : "解冻失败。");
        return ok2 ? 0 : 1;
    }

    private static int RunList()
    {
        var items = Native.ListWindowProcesses()
            .Where(x => !Fridge.IsProtected(x.Name) && !ConsoleLike.Contains(x.Name))
            .Take(20)
            .ToList();

        if (items.Count == 0)
        {
            Console.WriteLine("没有发现带窗口的进程。");
            return 0;
        }

        Console.WriteLine($"{"PID",-8}{"内存(MB)",-11}进程");
        Console.WriteLine(new string('-', 60));
        foreach (var it in items)
        {
            Console.WriteLine($"{it.Pid,-8}{it.Ws / 1024 / 1024,-11}{it.Name,-22}{Truncate(it.Title, 40)}");
        }
        Console.WriteLine();
        Console.WriteLine("用法：GameFridge freeze <PID>");
        return 0;
    }

    private static int RunStatus()
    {
        var list = Store.Prune(Store.Load());
        if (list.Count == 0)
        {
            Console.WriteLine("当前没有冻结的进程。");
            return 0;
        }

        Console.WriteLine($"{"PID",-8}{"内存(MB)",-11}{"释放(MB)",-11}{"状态",-10}进程");
        Console.WriteLine(new string('-', 70));
        foreach (var rec in list)
        {
            long ws = 0;
            try
            {
                using var p = Process.GetProcessById(rec.Pid);
                ws = p.WorkingSet64;
            }
            catch { }

            string state = Fridge.IsEffectivelySuspended(rec.Pid) ? "已挂起" : "运行中";
            Console.WriteLine($"{rec.Pid,-8}{ws / 1024 / 1024,-11}{rec.ReleasedRamMb,-11}{state,-10}{rec.DisplayName}");
        }
        return 0;
    }

    /// <summary>优先前台窗口；若前台是终端/自身，退回"工作集最大的窗口进程"。</summary>
    private static int ResolveTargetPid()
    {
        nint fg = Native.GetForegroundWindow();
        if (fg != 0)
        {
            Native.GetWindowThreadProcessId(fg, out uint fgPid);
            int pid = (int)fgPid;
            if (pid > 0 && pid != Environment.ProcessId)
            {
                try
                {
                    using var p = Process.GetProcessById(pid);
                    if (!Fridge.IsProtected(p.ProcessName) && !ConsoleLike.Contains(p.ProcessName))
                        return pid;
                }
                catch { }
            }
        }

        var best = Native.ListWindowProcesses()
            .Where(x => !Fridge.IsProtected(x.Name) && !ConsoleLike.Contains(x.Name))
            .OrderByDescending(x => x.Ws)
            .FirstOrDefault();

        if (best.Pid > 0)
        {
            Console.WriteLine($"自动选择：{best.Name}（{best.Title}，PID {best.Pid}，{best.Ws / 1024 / 1024} MB）");
        }
        return best.Pid;
    }

    private static string Truncate(string s, int max) =>
        string.IsNullOrEmpty(s) ? "" : (s.Length <= max ? s : s[..max] + "…");

    private static void PrintHelp()
    {
        Console.WriteLine("""
GameFridge —— 单机游戏一键冻结（挂起线程 + 会话静音 + 最小化 + 工作集回收）

用法：
  GameFridge                     双击/无参数：有冻结记录就全部解冻，否则冻结当前游戏
  GameFridge freeze [PID]        冻结指定进程（省略 PID 则用前台窗口进程）
  GameFridge thaw  [PID]         解冻指定进程（省略 PID 则全部解冻）
  GameFridge list                列出有窗口的候选进程及其内存占用
  GameFridge status              查看冻结清单与当前挂起状态

选项：
  --no-mute        不静音
  --no-minimize    不最小化窗口
  --no-trim        不回收工作集（只挂起）
  --force          忽略反作弊特征检测（仅单人模式使用）

说明：
  * 冻结只是把目标进程的所有线程挂起，并把它占的物理页尽量换出，不写快照、不改系统状态。
  * 提交内存不会减少，联机游戏会被服务器判定掉线。
  * 冻结需要与游戏同等或更高权限：游戏以管理员运行时，本程序也要以管理员运行。
""");
    }
}
