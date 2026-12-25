using System.Reflection;
using System.Windows.Threading;

namespace GameToolbox.Limiter;

internal enum LimitBackend { BuiltIn = 0, Rtss = 1 }

/// <summary>
/// 帧率锁定服务：管理「当前锁定的游戏 / 目标帧率 / 引擎后端」，
/// 内置引擎（注入 gtlimiter DLL + 共享内存）与 RTSS 后端都在这里调度。
/// 所有状态都在 UI 线程上读写；Tick 由主窗口定时器驱动（约 250ms）。
/// </summary>
internal sealed class FrameLimitService
{
    public const int MinFps = 10;
    public const int MaxFps = 240;
    public static readonly int[] Presets = { 30, 40, 45, 60, 90, 120 };

    private sealed class RtssStartResult
    {
        public bool Ok;
        public string Error = "";
        public string Notice = "";
    }

    private readonly AppSettings _settings;
    private readonly GameMonitor _monitor;
    private readonly Action<string, bool> _notify;
    private readonly LimiterSharedMemory _shm = new();
    private readonly Dictionary<string, string?> _antiCheatCache = new(StringComparer.OrdinalIgnoreCase);

    // ---------------- 对外状态 ----------------

    public LimitBackend Backend { get; private set; }
    public int TargetFps { get; private set; }
    public int MinValue => MinFps;
    public int MaxValue => MaxFps;

    public bool Active { get; private set; }
    public bool Busy { get; private set; }
    public string BusyText { get; private set; } = "";
    public int ActivePid { get; private set; }
    public string ActiveTitle { get; private set; } = "";
    public string ActiveProcName { get; private set; } = "";
    public string ActiveExePath { get; private set; } = "";
    public string LastError { get; private set; } = "";
    public string Notice { get; private set; } = "";
    public double MeasuredFps { get; private set; }

    public string RememberedExeName
    {
        get
        {
            try { return Path.GetFileName(_settings.LimitExePath); } catch { return _settings.LimitExePath; }
        }
    }
    public int RememberedFps => _settings.LimitFps;

    public event Action? Changed;

    // ---------------- 内部状态 ----------------

    private WindowEntry? _pending;
    private bool _pendingAuto;
    private int _lastAttemptPid;
    private int _startPhase; // 0 空闲 / 1 内置注入等待 / 3 RTSS 等待
    private long _startDeadline;
    private Task<bool>? _injectTask;
    private string _injectError = "";
    private Task<RtssStartResult>? _rtssTask;

    private long _lastFrameCount = -1;
    private long _lastSampleTs;
    private int _autoBlockedPid;
    private int _rtssTicks;
    private static readonly double TsToSec = 1.0 / Stopwatch.Frequency;
    private static readonly Stopwatch Clock = Stopwatch.StartNew();

    private static long NowMs() => Clock.ElapsedMilliseconds;

    public FrameLimitService(AppSettings settings, GameMonitor monitor, Action<string, bool> notify)
    {
        _settings = settings;
        _monitor = monitor;
        _notify = notify;
        Backend = _settings.LimitBackend == 1 ? LimitBackend.Rtss : LimitBackend.BuiltIn;
        TargetFps = Clamp(_settings.LimitFps);
    }

    public static int Clamp(int fps)
    {
        if (fps < MinFps) return MinFps;
        if (fps > MaxFps) return MaxFps;
        return fps;
    }

    // ------------------------------------------------------------ 用户操作

    public void SetTargetFps(int fps)
    {
        fps = Clamp(fps);
        if (fps == TargetFps) return;
        TargetFps = fps;
        _settings.LimitFps = fps;
        Settings.Save(_settings);

        if (Active)
        {
            if (Backend == LimitBackend.BuiltIn)
            {
                if (_shm.IsOpen) _shm.SetTargetFps(fps);
            }
            else
            {
                if (!RtssLimiter.Apply(fps, out string err))
                    LastError = "修改 RTSS 帧率失败：" + err;
                else
                    LastError = "";
            }
        }
        Changed?.Invoke();
    }

    public void SetBackend(LimitBackend backend)
    {
        if (backend == Backend || Busy) return;
        Backend = backend;
        _settings.LimitBackend = (int)backend;
        Settings.Save(_settings);
        LastError = "";
        Notice = "";

        if (Active)
        {
            var entry = new WindowEntry
            {
                Pid = ActivePid,
                Name = ActiveProcName,
                Title = ActiveTitle,
                ExePath = ActiveExePath
            };
            StopRuntime();
            BeginStart(entry, false);
        }
        else
        {
            Changed?.Invoke();
        }
    }

    public void SetRemember(bool remember)
    {
        _settings.LimitRemember = remember;
        if (!remember) _settings.LimitEnabled = false;
        Settings.Save(_settings);
        Changed?.Invoke();
    }

    public bool RememberEnabled => _settings.LimitRemember;

    public bool HasRememberedTarget =>
        _settings.LimitRemember && _settings.LimitEnabled && _settings.LimitExePath.Length > 0;

    public string? GetAntiCheatHit(WindowEntry? e)
    {
        if (e == null) return null;
        string key = e.ExePath.Length > 0 ? e.ExePath : e.Name;
        if (_antiCheatCache.TryGetValue(key, out string? hit)) return hit;
        try { hit = Fridge.DetectAntiCheat(e.Pid); } catch { hit = null; }
        _antiCheatCache[key] = hit;
        return hit;
    }

    /// <summary>页面上的大按钮：开启 / 关闭 / 改锁到当前目标。</summary>
    public void ToggleFor(WindowEntry? target)
    {
        if (Busy) return;

        if (Active)
        {
            if (target != null && target.Pid != ActivePid)
            {
                if (_monitor.Frozen != null && _monitor.Frozen.Pid == target.Pid)
                {
                    _notify("当前目标正在冰箱中冻结，请先解冻再开启锁帧。", true);
                    return;
                }
                StopRuntime();
                BeginStart(target, false);
            }
            else
            {
                StopByUser();
            }
            return;
        }

        if (target == null)
        {
            _notify("没有可锁帧的目标：请先启动游戏，再选定一个窗口。", true);
            return;
        }
        if (_monitor.Frozen != null && _monitor.Frozen.Pid == target.Pid)
        {
            _notify("当前目标正在冰箱中冻结，请先解冻再开启锁帧。", true);
            return;
        }
        BeginStart(target, false);
    }

    public void ToggleByHotkey()
    {
        if (Busy) return;
        if (Active)
        {
            StopByUser();
            _notify("已关闭锁帧", false);
            return;
        }
        _monitor.Refresh();
        var target = _monitor.Target;
        if (target == null)
        {
            _notify("没有可锁帧的目标游戏", true);
            return;
        }
        ToggleFor(target);
    }

    private void StopByUser()
    {
        string title = ActiveTitle;
        StopRuntime();
        _settings.LimitEnabled = false;
        Settings.Save(_settings);
        LastError = "";
        Notice = "";
        _notify(title.Length > 0 ? "已关闭「" + title + "」的锁帧" : "已关闭锁帧", false);
        Changed?.Invoke();
    }

    // ------------------------------------------------------------ 启动流程

    private void BeginStart(WindowEntry target, bool auto)
    {
        if (Busy) return;
        LastError = "";
        Notice = "";
        Busy = true;
        BusyText = auto ? "正在恢复锁帧…" : "正在启动锁帧…";
        _pending = target;
        _pendingAuto = auto;
        _lastAttemptPid = target.Pid;
        _injectTask = null;
        _rtssTask = null;
        _injectError = "";
        _startDeadline = NowMs() + 9000;

        if (Backend == LimitBackend.BuiltIn)
        {
            string? anti = GetAntiCheatHit(target);
            if (anti != null)
            {
                FailStart("检测到反作弊特征（" + anti + "），为避免封号拒绝注入内置引擎。可以换用 RTSS 引擎，或在游戏内设置帧率上限。");
                return;
            }

            if (!_shm.OpenOrCreate())
            {
                FailStart("无法创建共享内存（Local\\GameToolboxLimiter），内置引擎启动失败。");
                return;
            }

            int pid = target.Pid;
            // 该进程里已经有上一轮装好的钩子 → 直接复用
            if (_shm.DllReady == 1 && _shm.HookPid == pid && _shm.DllError == 0 && _shm.HookedApi != 0)
            {
                _shm.WriteSession(pid, TargetFps);
                Activate(target, LimitBackend.BuiltIn, "");
                return;
            }
            // 以前锁过这个进程、后来切去锁别的游戏：DLL 已驻留在游戏里，LoadLibrary 不会再触发 DllMain，
            // 直接把共享内存切回这个 PID，复用仍然生效的钩子。
            if (IsLimiterModuleLoaded(pid))
            {
                _shm.WriteSession(pid, TargetFps);
                _shm.WriteInt(LimiterSharedMemory.OffHookPid, pid);
                _shm.WriteInt(LimiterSharedMemory.OffDllReady, 1);
                _shm.WriteInt(LimiterSharedMemory.OffDllError, 0);
                _shm.WriteInt(LimiterSharedMemory.OffHookedApi, 1);
                Activate(target, LimitBackend.BuiltIn, "");
                return;
            }

            string? dll64 = EnsureDll(false);
            string? dll86 = EnsureDll(true);
            if (dll64 == null || dll86 == null)
            {
                FailStart("无法释放锁帧引擎文件（%LOCALAPPDATA%\\GameToolbox\\bin 写入失败）。");
                return;
            }

            _shm.ResetHookState();
            _shm.WriteSession(pid, TargetFps);
            _startPhase = 1;

            string p64 = dll64, p86 = dll86;
            int fps = TargetFps;
            Changed?.Invoke();

            _injectTask = Task.Run(() =>
            {
                bool ok = Injector.InjectDll(pid, p64, p86, out string err);
                if (!ok) _injectError = err;
                return ok;
            });
        }
        else
        {
            _startPhase = 3;
            int fps = TargetFps;
            int pid = target.Pid;
            string title = string.IsNullOrWhiteSpace(target.Title) ? target.Name : target.Title;
            Changed?.Invoke();
            _rtssTask = Task.Run(() => RtssWorker(pid, fps));
        }
    }

    private RtssStartResult RtssWorker(int pid, int fps)
    {
        var res = new RtssStartResult();
        DateTime? gameStart = null;
        try { using (var p = Process.GetProcessById(pid)) gameStart = p.StartTime; } catch { }

        if (!RtssLimiter.Apply(fps, out string err))
        {
            res.Error = err;
            return res;
        }
        res.Ok = true;

        DateTime? rtssStart = RtssLimiter.RtssStartTime;
        if (gameStart.HasValue && rtssStart.HasValue && rtssStart.Value > gameStart.Value.AddSeconds(1))
        {
            res.Notice = "RTSS 是在游戏启动之后才运行的，通常挂接不到已在运行的游戏；重启游戏后锁帧才会真正生效。";
        }
        return res;
    }

    private void Activate(WindowEntry entry, LimitBackend backend, string notice)
    {
        bool wasBusy = Busy;
        Busy = false;
        BusyText = "";
        Active = true;
        ActivePid = entry.Pid;
        ActiveTitle = string.IsNullOrWhiteSpace(entry.Title) ? entry.Name : entry.Title;
        ActiveProcName = entry.Name;
        ActiveExePath = entry.ExePath;
        MeasuredFps = 0;
        LastError = "";
        Notice = notice ?? "";
        _pending = null;
        _startPhase = 0;
        _injectTask = null;
        _rtssTask = null;
        _rtssTicks = 0;
        _autoBlockedPid = 0;
        _lastFrameCount = backend == LimitBackend.BuiltIn && _shm.IsOpen ? _shm.FrameCount : -1;
        _lastSampleTs = Stopwatch.GetTimestamp();

        _settings.LimitFps = TargetFps;
        _settings.LimitExePath = entry.ExePath;
        _settings.LimitProcessName = entry.Name;
        _settings.LimitEnabled = _settings.LimitRemember;
        Settings.Save(_settings);

        _notify("已锁定「" + ActiveTitle + "」到 " + TargetFps + " FPS" + (backend == LimitBackend.Rtss ? "（RTSS）" : ""), false);
        if (Notice.Length > 0) _notify(Notice, true);
        Changed?.Invoke();
    }

    private void FailStart(string message)
    {
        if (Backend == LimitBackend.BuiltIn && _shm.IsOpen) _shm.SetTargetFps(0);
        if (_pendingAuto) _autoBlockedPid = _lastAttemptPid;
        Busy = false;
        BusyText = "";
        _pending = null;
        _startPhase = 0;
        _injectTask = null;
        _rtssTask = null;
        LastError = message;
        _notify(message, true);
        Changed?.Invoke();
    }

    private void StopRuntime()
    {
        if (Backend == LimitBackend.BuiltIn)
        {
            try { if (_shm.IsOpen) _shm.SetTargetFps(0); } catch { }
        }
        else
        {
            try { RtssLimiter.Apply(0, out _); } catch { }
        }
        Active = false;
        ActivePid = 0;
        ActiveTitle = "";
        ActiveProcName = "";
        ActiveExePath = "";
        MeasuredFps = 0;
        Notice = "";
        _lastFrameCount = -1;
        _startPhase = 0;
    }

    // ------------------------------------------------------------ 定时驱动

    public void Tick()
    {
        bool changed = false;
        if (Busy) changed |= TickBusy();
        if (Active) changed |= TickActive();
        if (!Active && !Busy && HasRememberedTarget) changed |= TryAutoStart();
        if (changed) Changed?.Invoke();
    }

    private bool TickBusy()
    {
        if (_pending == null)
        {
            Busy = false;
            return true;
        }

        bool expired = NowMs() > _startDeadline;

        if (_startPhase == 1)
        {
            if (_shm.IsOpen) _shm.TouchHeartbeat();

            if (_injectTask != null && _injectTask.IsCompleted)
            {
                bool ok = false;
                try { ok = _injectTask.Result; } catch { ok = false; }
                if (!ok)
                {
                    FailStart(_injectError.Length > 0 ? "注入失败：" + _injectError : "注入失败。");
                    return true;
                }
                _injectTask = null;
            }

            if (_injectTask == null)
            {
                if (_shm.DllError != 0)
                {
                    FailStart(MapDllError(_shm.DllError));
                    return true;
                }
                if (_shm.DllReady == 1 && _shm.HookPid == _pending.Pid && _shm.HookedApi != 0)
                {
                    Activate(_pending, LimitBackend.BuiltIn, "");
                    return true;
                }
                if (expired)
                {
                    string suffix = Backend == LimitBackend.BuiltIn
                        ? "如果游戏使用 Vulkan/OpenGL（内置引擎不支持），请改用 RTSS 引擎。"
                        : "";
                    FailStart("内置引擎未能在游戏内完成初始化（超时）。" + suffix);
                    return true;
                }
            }
            return false;
        }

        if (_startPhase == 3)
        {
            if (_rtssTask != null && _rtssTask.IsCompleted)
            {
                RtssStartResult res;
                try { res = _rtssTask.Result; } catch (Exception ex) { res = new RtssStartResult { Error = ex.Message }; }
                _rtssTask = null;
                if (!res.Ok)
                {
                    FailStart("RTSS 启动失败：" + res.Error);
                    return true;
                }
                Activate(_pending, LimitBackend.Rtss, res.Notice);
                return true;
            }
            if (expired)
            {
                FailStart("RTSS 启动超时。");
                return true;
            }
            return false;
        }

        Busy = false;
        return true;
    }

    private bool TickActive()
    {
        if (ActivePid <= 0 || !IsProcessAlive(ActivePid, ActiveProcName))
        {
            OnGameGone();
            return true;
        }

        if (Backend == LimitBackend.BuiltIn)
        {
            if (!_shm.IsOpen)
            {
                StopWithError("锁帧共享内存已失效，锁帧已停止。");
                return true;
            }
            _shm.TouchHeartbeat();

            if (_shm.DllError != 0 && _shm.HookPid == ActivePid)
            {
                StopWithError(MapDllError(_shm.DllError));
                return true;
            }
            if (_shm.HookPid != ActivePid || _shm.DllReady != 1)
            {
                StopWithError("锁帧引擎不再响应（游戏可能重启了进程），已停止锁帧。");
                return true;
            }

            long nowTs = Stopwatch.GetTimestamp();
            double dt = (nowTs - _lastSampleTs) * TsToSec;
            long fc = _shm.FrameCount;
            if (dt >= 0.15)
            {
                double inst = fc >= _lastFrameCount ? (fc - _lastFrameCount) / dt : 0;
                if (inst < 0) inst = 0;
                if (inst > 600) inst = 600;
                double old = MeasuredFps;
                if (dt > 1.6 && fc == _lastFrameCount)
                    MeasuredFps = Math.Max(0, MeasuredFps * 0.4); // 暂停 / 冻结时衰减
                else
                    MeasuredFps = MeasuredFps <= 0.01 ? inst : MeasuredFps * 0.5 + inst * 0.5;
                _lastFrameCount = fc;
                _lastSampleTs = nowTs;
                return Math.Abs(MeasuredFps - old) > 0.05;
            }
            return false;
        }

        // ---- RTSS ----
        _rtssTicks++;
        if (_rtssTicks % 8 == 0)
        {
            if (!RtssLimiter.Running)
            {
                if (!RtssLimiter.EnsureRunning(out string err))
                {
                    StopWithError("RTSS 已退出，锁帧已停止：" + err);
                    return true;
                }
            }
            if (RtssLimiter.TryGetGlobalLimit(out int cur) && cur != TargetFps)
            {
                RtssLimiter.Apply(TargetFps, out _); // RTSS 配置被重置时补回去
            }
        }
        return false;
    }

    private void OnGameGone()
    {
        string title = ActiveTitle;
        if (Backend == LimitBackend.BuiltIn)
        {
            try { if (_shm.IsOpen) _shm.SetTargetFps(0); } catch { }
        }
        else
        {
            try { RtssLimiter.Apply(0, out _); } catch { }
        }
        Active = false;
        ActivePid = 0;
        ActiveTitle = "";
        ActiveProcName = "";
        ActiveExePath = "";
        MeasuredFps = 0;
        Notice = "";
        _lastFrameCount = -1;
        _startPhase = 0;
        // 保留 LimitEnabled：同一游戏重新启动时会自动恢复锁帧
        _notify("「" + title + "」已退出，锁帧已停止", false);
        Changed?.Invoke();
    }

    private void StopWithError(string message)
    {
        StopRuntime();
        LastError = message;
        _notify(message, true);
        Changed?.Invoke();
    }

    private bool TryAutoStart()
    {
        string exe = _settings.LimitExePath;
        if (exe.Length == 0) return false;
        WindowEntry? entry = _monitor.Entries.FirstOrDefault(
            e => string.Equals(e.ExePath, exe, StringComparison.OrdinalIgnoreCase));
        if (entry == null)
        {
            if (_autoBlockedPid != 0) _autoBlockedPid = 0;
            return false;
        }
        if (entry.Pid == _autoBlockedPid) return false;
        if (_monitor.Frozen != null && _monitor.Frozen.Pid == entry.Pid) return false;
        BeginStart(entry, true);
        return true;
    }

    private static bool IsProcessAlive(int pid, string procName)
    {
        try
        {
            using (var p = Process.GetProcessById(pid))
            {
                if (p.HasExited) return false;
                if (procName.Length == 0) return true;
                return string.Equals(p.ProcessName, procName, StringComparison.OrdinalIgnoreCase);
            }
        }
        catch { return false; }
    }

    // ------------------------------------------------------------ 退出

    /// <summary>退出工具箱时调用：停止运行时锁帧（保留「记住的锁帧设置」，下次打开自动恢复）。</summary>
    public void Shutdown()
    {
        try
        {
            if (Active)
            {
                if (Backend == LimitBackend.BuiltIn)
                {
                    if (_shm.IsOpen) _shm.SetTargetFps(0);
                }
                else
                {
                    RtssLimiter.Apply(0, out _);
                }
                Active = false;
            }
        }
        catch { }
        _shm.Dispose();
    }

    // ------------------------------------------------------------ 工具

    private static string MapDllError(int code)
    {
        switch (code)
        {
            case 1: return "锁帧引擎无法访问共享内存，启动失败。";
            case 2: return "在游戏内创建临时交换链失败。";
            case 3: return "修改交换链虚表失败。";
            case 4: return "未找到可挂钩的 Present 地址：游戏可能使用 Vulkan/OpenGL，请把引擎切换为 RTSS。";
            default: return "锁帧引擎初始化失败（错误码 " + code + "）。";
        }
    }

    /// <summary>目标进程的模块列表里是否已有 gtlimiter_*.dll（说明以前注入过、钩子还驻留着）。</summary>
    private static bool IsLimiterModuleLoaded(int pid)
    {
        IntPtr snap = LimiterNative.CreateToolhelp32Snapshot(
            LimiterNative.TH32CS_SNAPMODULE | LimiterNative.TH32CS_SNAPMODULE32, pid);
        if (snap == LimiterNative.INVALID_HANDLE_VALUE) return false;
        try
        {
            var entry = new LimiterNative.MODULEENTRY32W { dwSize = (uint)System.Runtime.InteropServices.Marshal.SizeOf(typeof(LimiterNative.MODULEENTRY32W)) };
            if (!LimiterNative.Module32FirstW(snap, ref entry)) return false;
            do
            {
                string name = entry.szModule ?? "";
                if (name.StartsWith("gtlimiter_", StringComparison.OrdinalIgnoreCase)) return true;
            } while (LimiterNative.Module32NextW(snap, ref entry));
            return false;
        }
        catch { return false; }
        finally { LimiterNative.CloseHandle(snap); }
    }

    private static string? EnsureDll(bool x86)
    {
        try
        {
            string resName = x86 ? "GameToolbox.Resources.gtlimiter_x86.dll" : "GameToolbox.Resources.gtlimiter_x64.dll";
            using (Stream? s = Assembly.GetExecutingAssembly().GetManifestResourceStream(resName))
            {
                if (s == null) return null;
                byte[] data = new byte[s.Length];
                int off = 0;
                while (off < data.Length)
                {
                    int n = s.Read(data, off, data.Length - off);
                    if (n <= 0) break;
                    off += n;
                }
                Directory.CreateDirectory(AppPaths.BinDir);
                string file = Path.Combine(AppPaths.BinDir, x86 ? "gtlimiter_x86.dll" : "gtlimiter_x64.dll");

                bool need = true;
                if (File.Exists(file))
                {
                    try
                    {
                        byte[] old = File.ReadAllBytes(file);
                        if (old.Length == data.Length)
                        {
                            need = false;
                            for (int i = 0; i < old.Length; i++)
                            {
                                if (old[i] != data[i]) { need = true; break; }
                            }
                        }
                    }
                    catch { need = true; }
                }
                if (need) File.WriteAllBytes(file, data);
                return file;
            }
        }
        catch { return null; }
    }
}