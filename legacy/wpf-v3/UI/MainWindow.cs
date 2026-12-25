using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Markup;
using System.Windows.Media;
using System.Windows.Shell;
using System.Windows.Threading;
using GameToolbox.Limiter;

namespace GameToolbox.UI;

/// <summary>
/// 工具箱主窗口：自定义标题栏 + 侧边栏导航 + 页面宿主 + 状态栏 + 弹窗层。
/// 负责：手柄/键盘输入路由、全局热键、定时驱动（扫描游戏 / 锁帧状态机）、窗口外观。
/// </summary>
internal sealed class MainWindow : Window
{
    private const int HOTKEY_FRIDGE = 0xA1;
    private const int HOTKEY_LIMIT = 0xA2;
    private const int WM_HOTKEY = 0x0312;
    private const uint MOD_NOREPEAT = 0x4000;

    [DllImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool RegisterHotKey(IntPtr hWnd, int id, uint fsModifiers, uint vk);

    [DllImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool UnregisterHotKey(IntPtr hWnd, int id);

    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int value, int size);

    private const string ScrollBarStyleXaml = @"
<ResourceDictionary xmlns=""http://schemas.microsoft.com/winfx/2006/xaml/presentation""
                    xmlns:x=""http://schemas.microsoft.com/winfx/2006/xaml"">
  <Style TargetType=""ScrollBar"">
    <Setter Property=""Width"" Value=""8""/>
    <Setter Property=""MinWidth"" Value=""8""/>
    <Setter Property=""Background"" Value=""Transparent""/>
    <Setter Property=""Template"">
      <Setter.Value>
        <ControlTemplate TargetType=""ScrollBar"">
          <Grid Background=""Transparent"" Margin=""1,2,1,2"">
            <Track x:Name=""PART_Track"" Orientation=""Vertical"" IsDirectionReversed=""True"">
              <Track.DecreaseRepeatButton>
                <RepeatButton Command=""ScrollBar.PageUpCommand"" Opacity=""0"" Focusable=""False""/>
              </Track.DecreaseRepeatButton>
              <Track.IncreaseRepeatButton>
                <RepeatButton Command=""ScrollBar.PageDownCommand"" Opacity=""0"" Focusable=""False""/>
              </Track.IncreaseRepeatButton>
              <Track.Thumb>
                <Thumb>
                  <Thumb.Template>
                    <ControlTemplate TargetType=""Thumb"">
                      <Border CornerRadius=""3"" Background=""#34435A""/>
                    </ControlTemplate>
                  </Thumb.Template>
                </Thumb>
              </Track.Thumb>
            </Track>
          </Grid>
        </ControlTemplate>
      </Setter.Value>
    </Setter>
  </Style>
</ResourceDictionary>";

    private sealed class DialogButton
    {
        public string Label = "";
        public ButtonTone Tone = ButtonTone.Ghost;
        public Action? Action;
        public bool Preferred;
    }

    private readonly AppSettings _settings;
    private GameMonitor _monitor = null!;
    private FrameLimitService _limiter = null!;
    private FridgeService _fridge = null!;
    private FocusEngine _focus = null!;
    private ToolboxContext _ctx = null!;

    private readonly List<ToolPage> _pages = new();
    private readonly Dictionary<string, ToolPage> _pagesById = new();
    private readonly Dictionary<string, FrameworkElement> _pageViews = new();
    private readonly Dictionary<string, NavButton> _navButtons = new();
    private ToolPage _current = null!;

    private Grid _root = null!;
    private Grid _pageHost = null!;
    private StackPanel _navPanel = null!;
    private TextBlock _sbName = null!;
    private TextBlock _sbSub = null!;
    private Border _sbPill = null!;
    private TextBlock _sbPillText = null!;
    private Border _statusDot = null!;
    private TextBlock _statusText = null!;
    private TextBlock _hints = null!;
    private IconButton _btnFill = null!;
    private Grid _overlay = null!;
    private Border _dialogCard = null!;
    private readonly List<IFocusable> _dialogFocus = new();
    private bool _dialogOpen;

    private readonly DispatcherTimer _tickTimer = new();
    private readonly DispatcherTimer _padTimer = new();
    private HwndSource? _hotkeySource;
    private bool _hotkeysRegistered;
    private int _tickN;
    private bool _statusOverride;
    private DateTime _statusExpire = DateTime.MinValue;
    private string _lastChromeSig = "";

    private bool _fillMode;
    private Rect _restoreBounds;
    private bool _closing;

    private ushort _prevButtons;
    private PadAction? _heldDir;
    private DateTime _nextRepeat = DateTime.MinValue;
    private int _repeatCount;

    // ------------------------------------------------------------ 初始化

    public MainWindow()
    {
        _settings = Settings.Load();

        Title = "GameToolbox 游戏工具箱";
        WindowStyle = WindowStyle.None;
        ResizeMode = ResizeMode.CanResize;
        WindowStartupLocation = WindowStartupLocation.Manual;
        Background = Theme.Bg;
        Foreground = Theme.Text;
        FontFamily = Theme.Font;
        UseLayoutRounding = true;
        SnapsToDevicePixels = true;
        TextOptions.SetTextFormattingMode(this, TextFormattingMode.Display);
        MinWidth = 1000;
        MinHeight = 620;

        try { Icon = AppIcon.Create(); } catch { }

        // 默认窗口尺寸：1180×720 居中；小屏掌机会在 OnSourceInitialized 里直接铺满工作区
        try
        {
            Rect wa = SystemParameters.WorkArea;
            double w = Math.Min(1180, Math.Max(960, wa.Width - 24));
            double h = Math.Min(720, Math.Max(580, wa.Height - 24));
            Width = w;
            Height = h;
            Left = wa.Left + (wa.Width - w) / 2;
            Top = wa.Top + (wa.Height - h) / 2;
        }
        catch { Width = 1180; Height = 720; }

        try
        {
            WindowChrome.SetWindowChrome(this, new WindowChrome
            {
                CaptionHeight = 0,
                ResizeBorderThickness = new Thickness(6),
                GlassFrameThickness = new Thickness(0),
                CornerRadius = new CornerRadius(0),
                UseAeroCaptionButtons = false
            });
        }
        catch { }

        try
        {
            Resources.MergedDictionaries.Add((ResourceDictionary)XamlReader.Parse(ScrollBarStyleXaml));
        }
        catch { }

        BuildServicesAndUi();

        SourceInitialized += (_, __) => OnSourceInitialized();
        Loaded += (_, __) => OnLoaded();
        Closing += OnClosing;
        PreviewKeyDown += OnPreviewKeyDown;

        _tickTimer.Interval = TimeSpan.FromMilliseconds(250);
        _tickTimer.Tick += (_, __) => OnTick();
        _padTimer.Interval = TimeSpan.FromMilliseconds(60);
        _padTimer.Tick += (_, __) => OnPadTick();
    }

    private void BuildServicesAndUi()
    {
        _monitor = new GameMonitor(_settings);
        _limiter = new FrameLimitService(_settings, _monitor, Notify);

        _root = new Grid { Background = Theme.Bg };
        _root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(44) });
        _root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        _root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(34) });
        Content = _root;

        _focus = new FocusEngine(_root);
        _fridge = new FridgeService(_settings, _monitor, _limiter, Dispatcher, Notify);
        _ctx = new ToolboxContext(_settings, _monitor, _fridge, _limiter, _focus, Notify, id => Navigate(id), RequestExit);
        _ctx.ShowProcessPicker = ShowProcessPicker;
        _ctx.HotkeysChanged = () => RegisterHotkeys(notifyOnFail: false);
        _ctx.HotkeyRecordingChanged = recording =>
        {
            if (recording) UnregisterHotkeys();
            else RegisterHotkeys(notifyOnFail: false);
        };
        _ctx.CurrentPageProvider = () => _current;

        // 标题栏
        FrameworkElement titleBar = BuildTitleBar();
        Grid.SetRow(titleBar, 0);
        _root.Children.Add(titleBar);

        // 主体：侧栏 + 页面宿主
        var bodyGrid = new Grid();
        Grid.SetRow(bodyGrid, 1);
        _root.Children.Add(bodyGrid);
        bodyGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(190) });
        bodyGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

        FrameworkElement sidebar = BuildSidebar();
        bodyGrid.Children.Add(sidebar);

        _pageHost = new Grid { Margin = new Thickness(22, 15, 22, 8) };
        Grid.SetColumn(_pageHost, 1);
        bodyGrid.Children.Add(_pageHost);

        // 状态栏
        FrameworkElement statusBar = BuildStatusBar();
        Grid.SetRow(statusBar, 2);
        _root.Children.Add(statusBar);

        // 弹窗层
        _dialogCard = new Border
        {
            Width = 540,
            Background = Theme.Card,
            BorderBrush = Theme.BorderLight,
            BorderThickness = new Thickness(1.5),
            CornerRadius = new CornerRadius(18),
            Padding = new Thickness(22, 20, 22, 18),
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center
        };
        _overlay = new Grid { Background = Theme.B("#B8000000"), Visibility = Visibility.Collapsed };
        _overlay.Children.Add(_dialogCard);
        Grid.SetRowSpan(_overlay, 3);
        _root.Children.Add(_overlay);

        // 页面（新增功能：在这里 new 一个 ToolPage 即可，导航与手柄切换自动接上）
        _pages.Add(new HomePage());
        _pages.Add(new FridgePage());
        _pages.Add(new LimiterPage());
        _pages.Add(new SettingsPage());

        foreach (ToolPage page in _pages)
        {
            FrameworkElement view = page.Build(_ctx);
            view.Visibility = Visibility.Collapsed;
            _pageViews[page.Id] = view;
            _pagesById[page.Id] = page;
            _pageHost.Children.Add(view);

            var nav = new NavButton(page.IconName, page.Title);
            string id = page.Id;
            nav.Clicked = () => Navigate(id);
            _navButtons[page.Id] = nav;
            _navPanel.Children.Add(nav);
        }

        Navigate("home", initial: true);
    }

    // ------------------------------------------------------------ 界面搭建

    private FrameworkElement BuildTitleBar()
    {
        var bar = new Border
        {
            Background = Theme.TitleBarBg,
            BorderBrush = Theme.B("#161E2B"),
            BorderThickness = new Thickness(0, 0, 0, 1)
        };
        var grid = new Grid();
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        var grad = new LinearGradientBrush();
        grad.StartPoint = new Point(0, 0);
        grad.EndPoint = new Point(1, 1);
        grad.GradientStops.Add(new GradientStop(Color.FromRgb(0x4C, 0x8D, 0xFF), 0));
        grad.GradientStops.Add(new GradientStop(Color.FromRgb(0x8B, 0x6C, 0xFF), 1));
        grad.Freeze();

        var logo = new Border
        {
            Width = 22,
            Height = 22,
            CornerRadius = new CornerRadius(6),
            Background = grad,
            Margin = new Thickness(14, 0, 0, 0),
            VerticalAlignment = VerticalAlignment.Center,
            Child = Icons.Get("extension", Brushes.White, 13)
        };
        grid.Children.Add(logo);

        var titlePanel = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        titlePanel.Margin = new Thickness(10, 0, 0, 0);
        titlePanel.Children.Add(Theme.T("游戏工具箱", 13, Theme.Text, semiBold: true));
        var ver = Theme.Pill("v3.0.0", Theme.B("#151D2B"), Theme.Text3, 10.5);
        ver.Margin = new Thickness(8, 0, 0, 0);
        titlePanel.Children.Add(ver);
        Grid.SetColumn(titlePanel, 1);
        grid.Children.Add(titlePanel);

        var btns = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 8, 0) };
        btns.Children.Add(new IconButton("minimize", "最小化", () => WindowState = WindowState.Minimized));
        _btnFill = new IconButton("maximize", "铺满工作区", ToggleFill);
        btns.Children.Add(_btnFill);
        btns.Children.Add(new IconButton("close", "关闭", () => Close(), dangerHover: true));
        Grid.SetColumn(btns, 2);
        grid.Children.Add(btns);

        bar.Child = grid;
        bar.MouseLeftButtonDown += (_, e) =>
        {
            if (e.ClickCount == 2)
            {
                ToggleFill();
                e.Handled = true;
                return;
            }
            if (_fillMode) return;
            if (e.ButtonState == MouseButtonState.Pressed)
            {
                try { DragMove(); } catch { }
            }
        };
        return bar;
    }

    private FrameworkElement BuildSidebar()
    {
        var border = new Border
        {
            Background = Theme.SidebarBg,
            BorderBrush = Theme.B("#161E2B"),
            BorderThickness = new Thickness(0, 0, 1, 0)
        };
        var dock = new DockPanel { LastChildFill = true };

        // 底部「当前目标」小卡片
        _sbName = Theme.T("—", 13, Theme.Text, semiBold: true);
        _sbName.Margin = new Thickness(0, 4, 0, 0);
        _sbSub = Theme.T("", 10.8, Theme.Text2);
        _sbSub.Margin = new Thickness(0, 2, 0, 0);
        _sbPillText = new TextBlock { FontSize = 10.8, FontWeight = FontWeights.SemiBold };
        _sbPill = new Border
        {
            CornerRadius = new CornerRadius(999),
            Padding = new Thickness(8, 3, 8, 3),
            HorizontalAlignment = HorizontalAlignment.Left,
            Margin = new Thickness(0, 9, 0, 0),
            Visibility = Visibility.Collapsed,
            Child = _sbPillText
        };
        var sbStack = new StackPanel();
        sbStack.Children.Add(Theme.T("当前目标", 10.5, Theme.Text3, semiBold: true));
        sbStack.Children.Add(_sbName);
        sbStack.Children.Add(_sbSub);
        sbStack.Children.Add(_sbPill);
        var bottom = new Border
        {
            Background = Theme.Card,
            BorderBrush = Theme.Border,
            BorderThickness = new Thickness(1.5),
            CornerRadius = new CornerRadius(13),
            Padding = new Thickness(12, 10, 10, 11),
            Margin = new Thickness(11, 8, 11, 12),
            Child = sbStack
        };
        DockPanel.SetDock(bottom, Dock.Bottom);
        dock.Children.Add(bottom);

        // 顶部导航
        _navPanel = new StackPanel { Margin = new Thickness(10, 14, 10, 0) };
        var navCaption = Theme.T("功能", 11, Theme.Text3, semiBold: true);
        navCaption.Margin = new Thickness(12, 0, 0, 8);
        _navPanel.Children.Add(navCaption);
        DockPanel.SetDock(_navPanel, Dock.Top);
        dock.Children.Add(_navPanel);

        dock.Children.Add(new Border());
        border.Child = dock;
        return border;
    }

    private FrameworkElement BuildStatusBar()
    {
        var bar = new Border
        {
            Background = Theme.B("#0C1017"),
            BorderBrush = Theme.B("#161E2B"),
            BorderThickness = new Thickness(0, 1, 0, 0)
        };
        var grid = new Grid { Margin = new Thickness(16, 0, 14, 0) };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        var left = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        _statusDot = new Border
        {
            Width = 8,
            Height = 8,
            CornerRadius = new CornerRadius(4),
            Background = Theme.Green,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(0, 0, 8, 0)
        };
        _statusText = Theme.T("就绪", 12, Theme.Text2);
        left.Children.Add(_statusDot);
        left.Children.Add(_statusText);
        grid.Children.Add(left);

        _hints = Theme.T("", 11.5, Theme.Text3);
        _hints.HorizontalAlignment = HorizontalAlignment.Right;
        _hints.FontFamily = new FontFamily("Segoe UI, Segoe UI Symbol, Microsoft YaHei UI");
        Grid.SetColumn(_hints, 1);
        grid.Children.Add(_hints);

        bar.Child = grid;
        return bar;
    }

    // ------------------------------------------------------------ 页面导航

    private void Navigate(string id, bool initial = false)
    {
        if (_dialogOpen) return;
        if (!_pagesById.TryGetValue(id, out ToolPage? page)) return;
        if (!initial && ReferenceEquals(_current, page))
        {
            _focus.Refresh();
            return;
        }

        _current?.OnHidden();
        _current = page;

        foreach (var kv in _pageViews)
            kv.Value.Visibility = kv.Key == id ? Visibility.Visible : Visibility.Collapsed;
        foreach (var kv in _navButtons)
            kv.Value.SetSelected(kv.Key == id);

        page.OnShown();
        _focus.SetBaseScope(() => _current.GetFocusables(), focusFirst: false);

        Dispatcher.BeginInvoke(DispatcherPriority.Loaded, new Action(() =>
        {
            if (!ReferenceEquals(_current, page)) return;
            IFocusable? def = page.DefaultFocus;
            if (def != null && def.CanFocus && page.GetFocusables().Contains(def))
                _focus.Focus(def);
            else
                _focus.Refresh();
        }));

        UpdateHints();
        _lastChromeSig = "";
        UpdateChrome();
    }

    private void CyclePage(int delta)
    {
        if (_pages.Count == 0) return;
        int idx = _pages.IndexOf(_current);
        if (idx < 0) idx = 0;
        int next = (idx + delta + _pages.Count) % _pages.Count;
        Navigate(_pages[next].Id);
    }

    private void ToggleSettings()
    {
        Navigate(_current != null && _current.Id == "settings" ? "home" : "settings");
    }

    // ------------------------------------------------------------ 定时驱动

    private void OnTick()
    {
        _tickN++;
        try
        {
            if (_tickN % 2 == 0) _monitor.Refresh();
        }
        catch { }
        try { _limiter.Tick(); } catch { }
        try { _current?.OnTick(); } catch { }

        if (_statusOverride && DateTime.Now >= _statusExpire)
        {
            _statusOverride = false;
            RestoreDefaultStatus();
        }
        UpdateChrome();
    }

    private void OnLoaded()
    {
        _tickTimer.Start();
        _padTimer.Start();

        try { _monitor.Refresh(true); } catch { }
        RegisterHotkeys(notifyOnFail: true);
        UpdateHints();
        UpdateChrome();
    }

    // ------------------------------------------------------------ 界面刷新

    private void Notify(string message, bool error)
    {
        try
        {
            _statusText.Text = message;
            _statusText.Foreground = error ? Theme.B("#FFB0B0") : Theme.Text;
            _statusDot.Background = error ? Theme.Red : Theme.Green;
            _statusOverride = true;
            _statusExpire = DateTime.Now.AddSeconds(error ? 6 : 4);
        }
        catch { }
    }

    private string DefaultStatusText()
    {
        string freeze = _monitor.Frozen != null ? "已冻结" : "未冻结";
        string limit = _limiter.Active ? _limiter.TargetFps + " FPS" : (_limiter.Busy ? "启动中" : "未开启");
        return "就绪  ·  游戏冰箱：" + freeze + "  ·  帧率锁定：" + limit;
    }

    private void RestoreDefaultStatus()
    {
        try
        {
            _statusText.Text = DefaultStatusText();
            _statusText.Foreground = Theme.Text2;
            _statusDot.Background = Theme.Green;
        }
        catch { }
    }

    private void UpdateHints()
    {
        try
        {
            string h = "Ⓐ 确认    Ⓑ 返回    LB / RB 切换页面    Ⓧ 刷新";
            if (_current != null && _current.PadYHint.Length > 0) h += "    Ⓨ " + _current.PadYHint;
            _hints.Text = h;
        }
        catch { }
    }

    private void UpdateChrome()
    {
        try
        {
            var mon = _monitor;
            var lim = _limiter;
            WindowEntry? target = mon.Target;
            FrozenRecord? frozen = mon.Frozen;

            string name, sub, pill;
            Brush pillBg = Theme.GreenBg, pillFg = Theme.Green;

            if (frozen != null)
            {
                name = string.IsNullOrWhiteSpace(frozen.DisplayName) ? frozen.ProcessName : frozen.DisplayName;
                sub = "PID " + frozen.Pid + (lim.Active && lim.ActivePid != frozen.Pid ? " · 另有游戏锁帧中" : "");
                pill = "已冻结";
                pillBg = Theme.AmberBg;
                pillFg = Theme.Amber;
            }
            else if (target != null)
            {
                name = string.IsNullOrWhiteSpace(target.Title) ? target.Name : target.Title;
                sub = "PID " + target.Pid;
                if (lim.Active && lim.ActivePid == target.Pid)
                {
                    pill = "锁帧中 · " + lim.TargetFps + " FPS";
                }
                else
                {
                    pill = "运行中";
                    pillBg = Theme.BlueSoft;
                    pillFg = Theme.B("#9CC2FF");
                }
            }
            else
            {
                name = "没有目标游戏";
                sub = "启动游戏后自动识别";
                pill = "";
                pillBg = Theme.B("#151C28");
                pillFg = Theme.Text3;
            }

            string sig = name + "|" + sub + "|" + pill;
            if (sig != _lastChromeSig)
            {
                _lastChromeSig = sig;
                _sbName.Text = name;
                _sbSub.Text = sub;
                _sbPill.Visibility = pill.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
                if (pill.Length > 0)
                {
                    _sbPill.Background = pillBg;
                    _sbPillText.Text = pill;
                    _sbPillText.Foreground = pillFg;
                }
            }

            if (!_statusOverride)
            {
                string def = DefaultStatusText();
                if (_statusText.Text != def) RestoreDefaultStatus();
            }
        }
        catch { }
    }

    // ------------------------------------------------------------ 输入（手柄）

    private void OnPadTick()
    {
        if (_closing) return;
        if (!XInput.TryReadAny(out PadState pad))
        {
            _prevButtons = 0;
            _heldDir = null;
            _repeatCount = 0;
            return;
        }

        ushort buttons = pad.Buttons;
        if (pad.LeftX > 18000) buttons |= 0x0008;
        else if (pad.LeftX < -18000) buttons |= 0x0004;
        if (pad.LeftY > 18000) buttons |= 0x0001;
        else if (pad.LeftY < -18000) buttons |= 0x0002;

        ushort pressed = (ushort)(buttons & ~_prevButtons);
        _prevButtons = buttons;
        DateTime now = DateTime.UtcNow;

        if ((pressed & 0x1000) != 0) DispatchAction(PadAction.A);
        if ((pressed & 0x2000) != 0) DispatchAction(PadAction.B);
        if ((pressed & 0x4000) != 0) DispatchAction(PadAction.X);
        if ((pressed & 0x8000) != 0) DispatchAction(PadAction.Y);
        if ((pressed & 0x0100) != 0) DispatchAction(PadAction.LB);
        if ((pressed & 0x0200) != 0) DispatchAction(PadAction.RB);
        if ((pressed & 0x0010) != 0) DispatchAction(PadAction.Start);
        if ((pressed & 0x0020) != 0 && !_dialogOpen) Navigate("home");

        ushort dirBits = (ushort)(buttons & 0x000F);
        PadAction? dir = null;
        if ((dirBits & 0x0001) != 0) dir = PadAction.Up;
        else if ((dirBits & 0x0002) != 0) dir = PadAction.Down;
        else if ((dirBits & 0x0004) != 0) dir = PadAction.Left;
        else if ((dirBits & 0x0008) != 0) dir = PadAction.Right;

        if (dir == null)
        {
            _heldDir = null;
            _repeatCount = 0;
            return;
        }
        if (_heldDir != dir)
        {
            _heldDir = dir;
            _repeatCount = 0;
            _nextRepeat = now.AddMilliseconds(420);
            DispatchAction(dir.Value);
            return;
        }
        if (now >= _nextRepeat)
        {
            _repeatCount++;
            int interval = _repeatCount < 4 ? 130 : (_repeatCount < 12 ? 75 : 42);
            _nextRepeat = now.AddMilliseconds(interval);
            DispatchAction(dir.Value);
        }
    }

    private void DispatchAction(PadAction action)
    {
        try
        {
            if (action == PadAction.Up || action == PadAction.Down || action == PadAction.Left || action == PadAction.Right)
            {
                _focus.MoveDirection(action);
                return;
            }
            switch (action)
            {
                case PadAction.A:
                    _focus.ActivateCurrent();
                    break;
                case PadAction.B:
                    HandleBack();
                    break;
                case PadAction.X:
                    DoRefresh();
                    break;
                case PadAction.Y:
                    _current?.OnPadY();
                    break;
                case PadAction.LB:
                    CyclePage(-1);
                    break;
                case PadAction.RB:
                    CyclePage(1);
                    break;
                case PadAction.Start:
                    ToggleSettings();
                    break;
            }
        }
        catch (Exception ex)
        {
            Notify("操作异常：" + ex.Message, true);
        }
    }

    private void HandleBack()
    {
        if (_dialogOpen)
        {
            CloseDialog();
            return;
        }
        if (_focus.Back()) return; // 搜索框：清空文字
        if (_current != null && _current.Id != "home")
        {
            Navigate("home");
            return;
        }
        RequestExit();
    }

    private void DoRefresh()
    {
        try { _monitor.Refresh(true); } catch { }
        try { _current?.OnRefresh(); } catch { }
        Notify("已刷新", false);
    }

    // ------------------------------------------------------------ 输入（键盘）

    private void OnPreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (_current is SettingsPage sp && sp.IsRecording)
        {
            sp.HandleKeyCapture(e);
            return;
        }

        // 搜索框聚焦输入时，方向键 / 空格 / 字母都交给 TextBox 自己处理
        if (Keyboard.FocusedElement is TextBox)
            return;

        PadAction? act = null;
        switch (e.Key)
        {
            case Key.Up: act = PadAction.Up; break;
            case Key.Down: act = PadAction.Down; break;
            case Key.Left: act = PadAction.Left; break;
            case Key.Right: act = PadAction.Right; break;
            case Key.Enter: act = PadAction.A; break;
            case Key.Space: act = PadAction.A; break;
            case Key.Escape:
            case Key.Back: act = PadAction.B; break;
            case Key.PageUp: act = PadAction.LB; break;
            case Key.PageDown:
            case Key.Tab: act = PadAction.RB; break;
            case Key.F5: act = PadAction.X; break;
            case Key.Y: act = PadAction.Y; break;
            case Key.D1: e.Handled = true; Navigate("home"); return;
            case Key.D2: e.Handled = true; Navigate("fridge"); return;
            case Key.D3: e.Handled = true; Navigate("limiter"); return;
            case Key.D4: e.Handled = true; Navigate("settings"); return;
        }
        if (act.HasValue)
        {
            e.Handled = true;
            DispatchAction(act.Value);
        }
    }

    // ------------------------------------------------------------ 弹窗

    private void ShowDialog(string title, FrameworkElement content, List<IFocusable>? extraFocus, IFocusable? preferred, params DialogButton[] buttons)
    {
        _dialogFocus.Clear();
        if (extraFocus != null) _dialogFocus.AddRange(extraFocus);

        var sp = new StackPanel();
        sp.Children.Add(Theme.T(title, 19, Theme.Text, bold: true));
        content.Margin = new Thickness(0, 12, 0, 0);
        sp.Children.Add(content);

        var row = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            HorizontalAlignment = HorizontalAlignment.Right,
            Margin = new Thickness(0, 18, 0, 0)
        };
        IFocusable? preferredBtn = null;
        foreach (DialogButton b in buttons)
        {
            Action? act = b.Action;
            var btn = new FlatButton(b.Label, null, b.Tone, 42, 13.5) { MinWidth = 108, Margin = new Thickness(8, 0, 0, 0) };
            btn.Activated += () =>
            {
                CloseDialog();
                act?.Invoke();
            };
            row.Children.Add(btn);
            _dialogFocus.Add(btn);
            if (b.Preferred) preferredBtn = btn;
        }
        sp.Children.Add(row);
        _dialogCard.Child = sp;

        _overlay.Visibility = Visibility.Visible;
        _dialogOpen = true;
        _focus.PushScope(() => _dialogFocus, preferred ?? preferredBtn ?? _dialogFocus.FirstOrDefault());
        // 弹窗刚显示时控件尚未完成布局，等布局完成后再把焦点落到目标控件上
        Dispatcher.BeginInvoke(DispatcherPriority.Loaded, new Action(() =>
        {
            if (_dialogOpen) _focus.Refresh();
        }));
    }

    private void CloseDialog()
    {
        if (!_dialogOpen) return;
        _dialogOpen = false;
        _overlay.Visibility = Visibility.Collapsed;
        _dialogCard.Child = null;
        _focus.PopScope();
    }

    private void RequestExit()
    {
        if (_dialogOpen) return;
        bool hasFrozen = _monitor.Frozen != null;
        var text = new TextBlock
        {
            Text = (hasFrozen ? "退出时会先解冻冰箱里的游戏。\n" : "") +
                   "正在进行的锁帧会被关闭；如果开启了「记住上次锁定的游戏」，下次运行该游戏时会自动恢复锁帧。\n退出后全局热键也会随之失效。",
            FontSize = 13.5,
            Foreground = Theme.Text2,
            TextWrapping = TextWrapping.Wrap,
            LineHeight = 22
        };
        ShowDialog("退出工具箱？", text, null, null,
            new DialogButton { Label = "取消", Tone = ButtonTone.Ghost, Preferred = true },
            new DialogButton { Label = "退出工具箱", Tone = ButtonTone.Danger, Action = () => Close() });
    }

    private void ShowProcessPicker(int currentPid, Action<int> onPick)
    {
        if (_dialogOpen) return;
        try { _monitor.Refresh(true); } catch { }
        List<WindowEntry> entries = _monitor.Entries;
        var rows = new List<IFocusable>();
        IFocusable? preferred = null;
        FrameworkElement content;

        if (entries.Count == 0)
        {
            content = new TextBlock
            {
                Text = "当前没有可选的游戏窗口。\n请先启动游戏，回到工具箱按 X 刷新后再试。",
                FontSize = 13.5,
                Foreground = Theme.Text2,
                TextWrapping = TextWrapping.Wrap,
                LineHeight = 22
            };
        }
        else
        {
            var panel = new StackPanel();
            foreach (WindowEntry e in entries)
            {
                string chip = "";
                Brush bg = Brushes.Transparent, fg = Theme.Text;
                if (_limiter.Active && _limiter.ActivePid == e.Pid)
                {
                    chip = "锁帧中"; bg = Theme.GreenBg; fg = Theme.Green;
                }
                else if (e.Pid == _monitor.TargetPid)
                {
                    chip = "当前目标"; bg = Theme.BlueSoft; fg = Theme.B("#9CC2FF");
                }
                else if (e.IsForeground)
                {
                    chip = "当前前台"; bg = Theme.B("#1B2433"); fg = Theme.Text2;
                }
                var r = new ProcessRow(e, null, chip, bg, fg, e.Pid == _monitor.TargetPid);
                int pid = e.Pid;
                r.Activated += () =>
                {
                    CloseDialog();
                    onPick(pid);
                };
                rows.Add(r);
                panel.Children.Add(r);
                if (preferred == null && pid == currentPid) preferred = r;
            }
            if (preferred == null) preferred = rows[0];
            content = new ScrollViewer
            {
                MaxHeight = 320,
                VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
                HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
                Focusable = false,
                Padding = new Thickness(0, 0, 2, 0),
                Content = panel
            };
        }

        ShowDialog("选择锁帧目标", content, rows, preferred,
            new DialogButton { Label = "取消", Tone = ButtonTone.Ghost });
    }

    // ------------------------------------------------------------ 全局热键

    private void UnregisterHotkeys()
    {
        try
        {
            if (_hotkeySource == null) return;
            IntPtr h = _hotkeySource.Handle;
            if (_hotkeysRegistered)
            {
                try { UnregisterHotKey(h, HOTKEY_FRIDGE); } catch { }
                try { UnregisterHotKey(h, HOTKEY_LIMIT); } catch { }
                _hotkeysRegistered = false;
            }
        }
        catch { }
    }

    private void RegisterHotkeys(bool notifyOnFail)
    {
        try
        {
            if (_hotkeySource == null)
            {
                var p = new HwndSourceParameters("GameToolboxHotkeySink")
                {
                    Width = 0,
                    Height = 0,
                    PositionX = 0,
                    PositionY = 0,
                    WindowStyle = 0,
                    ExtendedWindowStyle = 0x00000080
                };
                _hotkeySource = new HwndSource(p);
                _hotkeySource.AddHook(WndProc);
            }
            IntPtr h = _hotkeySource.Handle;
            if (_hotkeysRegistered)
            {
                try { UnregisterHotKey(h, HOTKEY_FRIDGE); } catch { }
                try { UnregisterHotKey(h, HOTKEY_LIMIT); } catch { }
            }

            bool okF = false, okL = false;
            try { okF = RegisterHotKey(h, HOTKEY_FRIDGE, _settings.FreezeMods | MOD_NOREPEAT, _settings.FreezeKey); } catch { }
            try { okL = RegisterHotKey(h, HOTKEY_LIMIT, _settings.LimitMods | MOD_NOREPEAT, _settings.LimitKey); } catch { }
            _ctx.FreezeHotkeyOk = okF;
            _ctx.LimitHotkeyOk = okL;
            _hotkeysRegistered = true;

            if (notifyOnFail)
            {
                if (!okF) Notify("热键 " + _ctx.FreezeHotkeyText + " 注册失败（可能被其它程序占用），可在设置里更换", true);
                else if (!okL) Notify("热键 " + _ctx.LimitHotkeyText + " 注册失败（可能被其它程序占用），可在设置里更换", true);
            }
        }
        catch { }
    }

    private IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (msg == WM_HOTKEY)
        {
            int id = wParam.ToInt32();
            if (id == HOTKEY_FRIDGE || id == HOTKEY_LIMIT)
            {
                handled = true;
                try
                {
                    Dispatcher.BeginInvoke(new Action(() =>
                    {
                        if (_closing) return;
                        try
                        {
                            if (id == HOTKEY_FRIDGE)
                            {
                                _monitor.Refresh();
                                _fridge.ToggleFor(_monitor.Target);
                            }
                            else
                            {
                                _limiter.ToggleByHotkey();
                            }
                        }
                        catch (Exception ex) { Notify("热键操作异常：" + ex.Message, true); }
                    }));
                }
                catch { }
            }
        }
        return IntPtr.Zero;
    }

    // ------------------------------------------------------------ 窗口外观 / 生命周期

    private void OnSourceInitialized()
    {
        IntPtr hwnd = IntPtr.Zero;
        try { hwnd = new WindowInteropHelper(this).Handle; } catch { }
        if (hwnd != IntPtr.Zero)
        {
            try
            {
                int round = 2; // DWMWCP_ROUND（Win11 生效，Win10 忽略）
                DwmSetWindowAttribute(hwnd, 33, ref round, 4);
            }
            catch { }
            try
            {
                int shadow = 1; // DWMWA_NCRENDERING_POLICY
                DwmSetWindowAttribute(hwnd, 2, ref shadow, 4);
            }
            catch { }
        }

        // 掌机小屏（7 寸 1280×800 / 1920×1080 高缩放）直接铺满工作区
        try
        {
            Rect wa = SystemParameters.WorkArea;
            if (wa.Width < 1280 || wa.Height < 820)
            {
                _fillMode = true;
                ResizeMode = ResizeMode.NoResize;
                MinWidth = 0;
                MinHeight = 0;
                Left = wa.Left;
                Top = wa.Top;
                Width = wa.Width;
                Height = wa.Height;
                _btnFill?.SetIcon("restore");
            }
        }
        catch { }
    }

    private void ToggleFill()
    {
        try
        {
            if (!_fillMode)
            {
                _restoreBounds = new Rect(Left, Top, Width, Height);
                Rect wa = SystemParameters.WorkArea;
                _fillMode = true;
                ResizeMode = ResizeMode.NoResize;
                MinWidth = 0;
                MinHeight = 0;
                Left = wa.Left;
                Top = wa.Top;
                Width = wa.Width;
                Height = wa.Height;
                _btnFill.SetIcon("restore");
            }
            else
            {
                _fillMode = false;
                MinWidth = 1000;
                MinHeight = 620;
                ResizeMode = ResizeMode.CanResize;
                double w = Math.Max(_restoreBounds.Width, 1000);
                double h = Math.Max(_restoreBounds.Height, 620);
                Left = _restoreBounds.Left;
                Top = _restoreBounds.Top;
                Width = w;
                Height = h;
                _btnFill.SetIcon("maximize");
            }
        }
        catch { }
    }

    private void OnClosing(object? sender, CancelEventArgs e)
    {
        if (_closing) return;
        if (_fridge.Busy)
        {
            e.Cancel = true;
            Notify("正在冻结 / 解冻，请稍候再退出…", true);
            return;
        }
        _closing = true;
        try { _tickTimer.Stop(); _padTimer.Stop(); } catch { }
        try
        {
            if (_hotkeySource != null)
            {
                UnregisterHotKey(_hotkeySource.Handle, HOTKEY_FRIDGE);
                UnregisterHotKey(_hotkeySource.Handle, HOTKEY_LIMIT);
                _hotkeySource.Dispose();
                _hotkeySource = null;
            }
        }
        catch { }
        try { _limiter.Shutdown(); } catch { }
        try { Fridge.ThawAll(); } catch { }
    }

    /// <summary>注销 / 关机时由 Program 调用。</summary>
    public void OnSessionEnding()
    {
        _closing = true;
        try { _limiter.Shutdown(); } catch { }
        try { Fridge.ThawAll(); } catch { }
    }
}