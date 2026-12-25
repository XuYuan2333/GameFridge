using System.Windows.Threading;
using GameToolbox.Limiter;

namespace GameToolbox;

/// <summary>
/// 游戏冰箱服务：把「冻结 / 解冻」的异步流程、忙碌状态与结果提示从界面里拆出来。
/// 逻辑沿用原 GameFridge v2.1（冻结前解冻其它记录、静音 + 最小化 + 裁剪工作集）。
/// </summary>
internal sealed class FridgeService
{
    private readonly AppSettings _settings;
    private readonly GameMonitor _monitor;
    private readonly FrameLimitService _limiter;
    private readonly Dispatcher _dispatcher;
    private readonly Action<string, bool> _notify;

    public bool Busy { get; private set; }
    public string BusyText { get; private set; } = "";

    public event Action? Changed;

    public FridgeService(AppSettings settings, GameMonitor monitor, FrameLimitService limiter,
        Dispatcher dispatcher, Action<string, bool> notify)
    {
        _settings = settings;
        _monitor = monitor;
        _limiter = limiter;
        _dispatcher = dispatcher;
        _notify = notify;
    }

    public bool HasFrozen => _monitor.Frozen != null;

    private void PostUi(Action action)
    {
        try
        {
            if (!_dispatcher.HasShutdownStarted) _dispatcher.BeginInvoke(action);
        }
        catch { }
    }

    private void SetBusy(bool busy, string text)
    {
        Busy = busy;
        BusyText = text;
        Changed?.Invoke();
    }

    /// <summary>按当前状态切换：有冻结记录 → 解冻；否则冻结传入的目标。</summary>
    public void ToggleFor(WindowEntry? target)
    {
        if (Busy) return;

        FrozenRecord? rec = null;
        try { rec = Store.Prune(Store.Load()).FirstOrDefault(); } catch { }

        if (rec != null)
        {
            Thaw(rec);
            return;
        }

        if (target == null)
        {
            _notify("没有可冻结的进程：请先启动游戏，或在游戏冰箱页的列表中选定一个。", true);
            return;
        }

        if (_limiter.Active && _limiter.ActivePid == target.Pid)
        {
            _notify("这个游戏正在锁帧，请先关闭锁帧再冻结。", true);
            return;
        }

        Freeze(target);
    }

    private void Freeze(WindowEntry target)
    {
        int pid = target.Pid;
        string name = target.Name;
        string path = target.ExePath;
        string title = string.IsNullOrWhiteSpace(target.Title) ? target.Name : target.Title;

        SetBusy(true, "正在冻结…");
        Task.Run(() =>
        {
            bool ok = false;
            string msg = "";
            try
            {
                foreach (var other in Store.Prune(Store.Load())) Fridge.Thaw(other, false);
                Fridge.Freeze(pid, true, true, true, false, out msg);
                ok = true;
            }
            catch (Exception ex) { msg = ex.Message; }

            PostUi(() =>
            {
                if (ok)
                {
                    _settings.LastTargetName = name;
                    _settings.LastTargetPath = path;
                    Settings.Save(_settings);
                }
                Busy = false;
                BusyText = "";
                if (ok) _notify("已冻结「" + title + "」：" + msg, false);
                else _notify("冻结失败：" + msg, true);
                _monitor.Refresh(true);
                Changed?.Invoke();
            });
        });
    }

    private void Thaw(FrozenRecord rec)
    {
        string title = string.IsNullOrWhiteSpace(rec.DisplayName) ? rec.ProcessName : rec.DisplayName;
        SetBusy(true, "正在解冻…");
        Task.Run(() =>
        {
            bool ok = false;
            try { ok = Fridge.Thaw(rec, true); } catch { }

            PostUi(() =>
            {
                Busy = false;
                BusyText = "";
                if (ok) _notify("已解冻「" + title + "」", false);
                else _notify("解冻失败：进程可能已退出，或需要管理员权限", true);
                _monitor.Refresh(true);
                Changed?.Invoke();
            });
        });
    }

    public void UnfreezeIfAny()
    {
        if (Busy) return;
        FrozenRecord? rec = null;
        try { rec = Store.Prune(Store.Load()).FirstOrDefault(); } catch { }
        if (rec != null) Thaw(rec);
    }
}