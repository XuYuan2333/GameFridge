using System.Windows;
using System.Windows.Controls;
using GameToolbox.Limiter;

namespace GameToolbox.UI;

/// <summary>页面上下文：服务实例 + 跨页面能力（导航、提示、弹窗、退出）。</summary>
internal sealed class ToolboxContext
{
    public AppSettings Settings { get; }
    public GameMonitor Monitor { get; }
    public FridgeService Fridge { get; }
    public FrameLimitService Limiter { get; }
    public FocusEngine Focus { get; }
    public Action<string, bool> Notify { get; }
    public Action<string> Navigate { get; }
    public Action RequestExit { get; }

    /// <summary>在当前焦点 scope 上打开「选择进程」弹窗：(当前目标 PID, 选中回调)。</summary>
    public Action<int, Action<int>>? ShowProcessPicker { get; set; }
    /// <summary>设置页修改热键后调用，由主窗口重新注册并回写两个 Ok 标记。</summary>
    public Action? HotkeysChanged { get; set; }
    /// <summary>设置页开始/结束录制热键时调用：录制期间临时注销全局热键，避免把要录制的组合直接触发掉。</summary>
    public Action<bool>? HotkeyRecordingChanged { get; set; }
    /// <summary>当前正在显示的页面（由主窗口维护）。</summary>
    public Func<ToolPage?>? CurrentPageProvider { get; set; }
    public bool IsCurrent(ToolPage page) => CurrentPageProvider != null && ReferenceEquals(CurrentPageProvider(), page);
    public bool FreezeHotkeyOk { get; set; } = true;
    public bool LimitHotkeyOk { get; set; } = true;
    public string FreezeHotkeyText => HotkeyText.Format(Settings.FreezeMods, Settings.FreezeKey);
    public string LimitHotkeyText => HotkeyText.Format(Settings.LimitMods, Settings.LimitKey);

    public ToolboxContext(AppSettings settings, GameMonitor monitor, FridgeService fridge,
        FrameLimitService limiter, FocusEngine focus, Action<string, bool> notify, Action<string> navigate,
        Action requestExit)
    {
        Settings = settings;
        Monitor = monitor;
        Fridge = fridge;
        Limiter = limiter;
        Focus = focus;
        Notify = notify;
        Navigate = navigate;
        RequestExit = requestExit;
    }
}

/// <summary>
/// 工具箱页面的基类。新增功能只需要：继承 ToolPage → 返回页面 UI → 返回可聚焦控件列表
/// → 在 MainWindow 里 new 出来加进列表，侧边栏导航 / LB RB 切换会自动接上。
/// </summary>
internal abstract class ToolPage
{
    public ToolboxContext Ctx { get; private set; } = null!;

    public abstract string Id { get; }
    public abstract string Title { get; }
    public abstract string Subtitle { get; }
    public abstract string IconName { get; }
    /// <summary>底部状态栏的 Y 键提示（空 = 本页无 Y 功能）。</summary>
    public virtual string PadYHint => "";
    /// <summary>进入页面时默认聚焦的控件（null = 第一个可聚焦控件）。</summary>
    public virtual IFocusable? DefaultFocus => null;

    public FrameworkElement Build(ToolboxContext ctx)
    {
        Ctx = ctx;
        return BuildCore();
    }

    protected abstract FrameworkElement BuildCore();

    /// <summary>本页当前所有可聚焦控件（按需实时计算，空列表表示无）。</summary>
    public abstract List<IFocusable> GetFocusables();

    /// <summary>页面切入时调用（首次或每次）。</summary>
    public virtual void OnShown() { }

    /// <summary>页面切走时调用。</summary>
    public virtual void OnHidden() { }

    /// <summary>主窗口定时器驱动（约 250ms）。</summary>
    public virtual void OnTick() { }

    /// <summary>X 键 / F5：刷新。</summary>
    public virtual void OnRefresh() { }

    /// <summary>Y 键：本页自定义动作。</summary>
    public virtual void OnPadY() { }

    protected FrameworkElement BuildHeader()
    {
        var sp = new StackPanel();
        sp.Children.Add(Theme.T(Title, 23, Theme.Text, bold: true));
        var sub = Theme.T(Subtitle, 12.5, Theme.Text2);
        sub.Margin = new Thickness(0, 4, 0, 0);
        sp.Children.Add(sub);
        return sp;
    }
}