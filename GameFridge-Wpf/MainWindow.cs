using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Markup;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace GameFridge;

internal enum PadAction { Up, Down, Left, Right, A, B, X, Y, Start, Back }

internal sealed class RowVm
{
    public int Pid { get; set; }
    public WindowEntry Entry { get; set; } = null!;
    public BitmapSource? Icon { get; set; }
    public string Title { get; set; } = "";
    public string Sub { get; set; } = "";
    public string Chip { get; set; } = "";
    public Brush ChipBg { get; set; } = Brushes.Transparent;
    public Brush ChipFg { get; set; } = Brushes.White;
    public Visibility ChipVis { get; set; } = Visibility.Collapsed;
}

internal sealed class MainWindow : Window
{
    private const int HOTKEY_ID = 0xA1;
    private const int WM_HOTKEY = 0x0312;

    [DllImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool RegisterHotKey(IntPtr hWnd, int id, uint fsModifiers, uint vk);

    [DllImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool UnregisterHotKey(IntPtr hWnd, int id);

    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int value, int size);

    private static readonly HashSet<string> HiddenNames = new(StringComparer.OrdinalIgnoreCase)
    {
        "system", "idle", "registry", "memcompression", "smss", "csrss", "wininit", "winlogon",
        "services", "lsass", "svchost", "dwm", "explorer", "fontdrvhost", "sihost", "taskhostw",
        "ctfmon", "conhost", "audiodg", "dllhost", "runtimebroker", "searchhost", "searchapp",
        "shellexperiencehost", "startmenuexperiencehost", "textinputhost", "applicationframehost",
        "lockapp", "widgets", "widgetservice", "systemsettings", "gamefridge", "backgroundtaskhost",
        "taskmgr", "cmd", "powershell", "pwsh", "windowsterminal", "openconsole"
    };

    private static readonly HashSet<string> NonGameNames = new(StringComparer.OrdinalIgnoreCase)
    {
        "chrome", "msedge", "firefox", "opera", "brave", "vivaldi", "iexplore", "360chrome", "qqbrowser",
        "steam", "steamwebhelper", "epicgameslauncher", "eadesktop", "origin", "ubisoftconnect", "upc",
        "battlenet", "weixin", "wechat", "qq", "telegram", "discord", "kook", "yy", "dingtalk",
        "wemeet", "feishu", "lark", "notepad", "wordpad", "winword", "excel", "powerpnt", "wps", "et", "wpp",
        "code", "devenv", "notepad++", "everything", "7zfm", "winrar", "thunder", "baidunetdisk",
        "gamefridge", "halodeck", "armourycrate", "armourycratese", "acse", "myasus", "xbox", "xboxapp"
    };

    // ---------------- XAML 模板（运行时解析，避免 XAML 编译依赖） ----------------

    private const string ItemTemplateXaml = @"
<DataTemplate xmlns=""http://schemas.microsoft.com/winfx/2006/xaml/presentation""
              xmlns:x=""http://schemas.microsoft.com/winfx/2006/xaml"">
  <Grid Height=""62"">
    <Grid.ColumnDefinitions>
      <ColumnDefinition Width=""Auto""/>
      <ColumnDefinition Width=""*""/>
      <ColumnDefinition Width=""Auto""/>
    </Grid.ColumnDefinitions>
    <Image Source=""{Binding Icon}"" Width=""34"" Height=""34"" VerticalAlignment=""Center"" Margin=""8,0,12,0""
           RenderOptions.BitmapScalingMode=""HighQuality""/>
    <StackPanel Grid.Column=""1"" VerticalAlignment=""Center"">
      <TextBlock Text=""{Binding Title}"" FontSize=""13.5"" FontWeight=""SemiBold"" Foreground=""#F3F5F9"" TextTrimming=""CharacterEllipsis""/>
      <TextBlock Text=""{Binding Sub}"" FontSize=""11.5"" Foreground=""#98A2B3"" Margin=""0,3,0,0"" TextTrimming=""CharacterEllipsis""/>
    </StackPanel>
    <Border Grid.Column=""2"" CornerRadius=""10"" Padding=""9,4"" VerticalAlignment=""Center"" Margin=""8,0,10,0""
            Background=""{Binding ChipBg}"" Visibility=""{Binding ChipVis}"">
      <TextBlock Text=""{Binding Chip}"" FontSize=""11"" FontWeight=""SemiBold"" Foreground=""{Binding ChipFg}""/>
    </Border>
  </Grid>
</DataTemplate>";

    private const string ItemContainerStyleXaml = @"
<Style xmlns=""http://schemas.microsoft.com/winfx/2006/xaml/presentation""
       xmlns:x=""http://schemas.microsoft.com/winfx/2006/xaml"" TargetType=""ListBoxItem"">
  <Setter Property=""Padding"" Value=""0""/>
  <Setter Property=""Margin"" Value=""0,1""/>
  <Setter Property=""HorizontalContentAlignment"" Value=""Stretch""/>
  <Setter Property=""FocusVisualStyle"" Value=""{x:Null}""/>
  <Setter Property=""Template"">
    <Setter.Value>
      <ControlTemplate TargetType=""ListBoxItem"">
        <Border x:Name=""Bd"" CornerRadius=""10"" Background=""Transparent"">
          <ContentPresenter/>
        </Border>
        <ControlTemplate.Triggers>
          <Trigger Property=""IsMouseOver"" Value=""True"">
            <Setter TargetName=""Bd"" Property=""Background"" Value=""#1B222C""/>
          </Trigger>
          <Trigger Property=""IsSelected"" Value=""True"">
            <Setter TargetName=""Bd"" Property=""Background"" Value=""#223A63""/>
          </Trigger>
        </ControlTemplate.Triggers>
      </ControlTemplate>
    </Setter.Value>
  </Setter>
</Style>";

    private const string ScrollBarStyleXaml = @"
<Style xmlns=""http://schemas.microsoft.com/winfx/2006/xaml/presentation""
       xmlns:x=""http://schemas.microsoft.com/winfx/2006/xaml"" TargetType=""ScrollBar"">
  <Setter Property=""Width"" Value=""10""/>
  <Setter Property=""MinWidth"" Value=""10""/>
  <Setter Property=""Background"" Value=""Transparent""/>
  <Setter Property=""Template"">
    <Setter.Value>
      <ControlTemplate TargetType=""ScrollBar"">
        <Grid Background=""Transparent"" Margin=""2,2,2,2"">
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
                    <Border CornerRadius=""3"" Background=""#3A4352""/>
                  </ControlTemplate>
                </Thumb.Template>
              </Thumb>
            </Track.Thumb>
          </Track>
        </Grid>
      </ControlTemplate>
    </Setter.Value>
  </Setter>
</Style>";

    private const string TextBoxStyleXaml = @"
<Style xmlns=""http://schemas.microsoft.com/winfx/2006/xaml/presentation""
       xmlns:x=""http://schemas.microsoft.com/winfx/2006/xaml"" TargetType=""TextBox"">
  <Setter Property=""Foreground"" Value=""#F3F5F9""/>
  <Setter Property=""CaretBrush"" Value=""#F3F5F9""/>
  <Setter Property=""SelectionBrush"" Value=""#4C8DFF""/>
  <Setter Property=""FontSize"" Value=""13""/>
  <Setter Property=""Template"">
    <Setter.Value>
      <ControlTemplate TargetType=""TextBox"">
        <Border x:Name=""bd"" CornerRadius=""10"" Background=""#11151B"" BorderBrush=""#2A313C"" BorderThickness=""1"" Padding=""12,0"">
          <ScrollViewer x:Name=""PART_ContentHost"" VerticalAlignment=""Center"" Focusable=""False""/>
        </Border>
        <ControlTemplate.Triggers>
          <Trigger Property=""IsKeyboardFocused"" Value=""True"">
            <Setter TargetName=""bd"" Property=""BorderBrush"" Value=""#4C8DFF""/>
          </Trigger>
        </ControlTemplate.Triggers>
      </ControlTemplate>
    </Setter.Value>
  </Setter>
</Style>";

    // ---------------- 状态 ----------------

    private readonly AppSettings _settings;
    private readonly System.Drawing.Icon _appIcon;
    private readonly DispatcherTimer _scanTimer = new DispatcherTimer();
    private readonly DispatcherTimer _padTimer = new DispatcherTimer();

    private List<WindowEntry> _entries = new List<WindowEntry>();
    private int _manualPid;
    private int _targetPid;
    private bool _busy;
    private bool _recording;
    private bool _hotkeyOk;
    private bool _suppressSel;
    private string _lastListSig = "";
    private DateTime _statusExpire = DateTime.MinValue;
    private double _dpiScale = 1.0;

    private ushort _prevButtons;
    private int _heldDir;
    private DateTime _nextRepeat = DateTime.MinValue;

    // ---------------- 控件 ----------------

    private Grid _root = null!;
    private FlatButton _btnHide = null!;
    private Image _picIcon = null!;
    private TextBlock _lblName = null!;
    private Border _badge = null!;
    private TextBlock _badgeText = null!;
    private TextBlock _lblMeta = null!;
    private TextBlock _lblPath = null!;
    private FlatButton _btnToggle = null!;
    private FlatButton _btnRefresh = null!;
    private System.Windows.Controls.TextBox _search = null!;
    private TextBlock _placeholder = null!;
    private ListBox _lst = null!;
    private TextBlock _lblEmpty = null!;
    private TextBlock _lblStatus = null!;
    private TextBlock _lblHotkey = null!;
    private FlatButton _btnRecord = null!;

    public MainWindow()
    {
        _settings = Settings.Load();
        _appIcon = AppIcons.CreateAppTrayIcon();

        Title = "GameFridge 游戏冰箱";
        Icon = AppIcons.FromIconHandle(_appIcon.Handle);
        Width = 664;
        Height = 676;
        MinWidth = 540;
        MinHeight = 560;
        WindowStartupLocation = WindowStartupLocation.CenterScreen;
        Background = Theme.BgB;
        Foreground = Theme.TextB;
        FontFamily = new FontFamily("Microsoft YaHei UI");
        UseLayoutRounding = true;
        SnapsToDevicePixels = true;
        ResizeMode = ResizeMode.CanResize;

        BuildUi();
        ApplyFitScale();

        SourceInitialized += OnSourceInitialized;
        Loaded += OnLoaded;
        IsVisibleChanged += (_, __) => { _scanTimer.Interval = TimeSpan.FromMilliseconds(IsVisible ? 700 : 1500); };
        Closing += OnClosing;

        _scanTimer.Interval = TimeSpan.FromMilliseconds(700);
        _scanTimer.Tick += (_, __) => { if (!_busy) ScanAndRefresh(); };
        _padTimer.Interval = TimeSpan.FromMilliseconds(60);
        _padTimer.Tick += (_, __) => OnPadTick();
    }

    // ------------------------------------------------------------------ 基础工具

    private static string FormatBytes(long bytes)
    {
        if (bytes <= 0) return "0 MB";
        double mb = bytes / 1048576.0;
        if (mb >= 1024) return (mb / 1024.0).ToString("0.00") + " GB";
        if (mb >= 100) return mb.ToString("0") + " MB";
        return mb.ToString("0.0") + " MB";
    }

    private int IconPx(int dip)
    {
        return Math.Max(16, (int)Math.Round(dip * _dpiScale));
    }

    private static TextBlock Tb(string text, double size, Brush fg, FontWeight weight, TextTrimming trim = TextTrimming.None)
    {
        return new TextBlock
        {
            Text = text,
            FontSize = size,
            Foreground = fg,
            FontWeight = weight,
            TextTrimming = trim,
            VerticalAlignment = VerticalAlignment.Center
        };
    }

    private FlatButton SmallButton(string text, double height)
    {
        var b = new FlatButton(text, Theme.Panel, Theme.PanelHover, Theme.PanelHover, Theme.Disabled,
            Theme.Text, Theme.Muted, 9, 12, FontWeights.Normal, new Thickness(13, 0, 13, 0));
        b.Height = height;
        b.VerticalAlignment = VerticalAlignment.Center;
        return b;
    }

    // ------------------------------------------------------------------ 界面搭建

    private void BuildUi()
    {
        _root = new Grid
        {
            Margin = new Thickness(16, 10, 16, 12)
        };
        _root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); // 标题
        _root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); // 目标卡片
        _root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); // 大按钮
        _root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); // 列表头
        _root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); // 搜索
        _root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) }); // 列表
        _root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); // 底部

        // ---- Row0：标题 + 退出 ----
        var header = new Grid();
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        var titleStack = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        titleStack.Children.Add(Tb("游戏冰箱", 19, Theme.TextB, FontWeights.SemiBold));
        var subTitle = Tb("  GameFridge", 11.5, Theme.MutedB, FontWeights.Normal);
        subTitle.Margin = new Thickness(6, 4, 0, 0);
        subTitle.VerticalAlignment = VerticalAlignment.Bottom;
        titleStack.Children.Add(subTitle);
        Grid.SetColumn(titleStack, 0);
        header.Children.Add(titleStack);

        _btnHide = SmallButton("退出", 32);
        _btnHide.Clicked += (_, __) => ExitApp();
        Grid.SetColumn(_btnHide, 1);
        header.Children.Add(_btnHide);
        Grid.SetRow(header, 0);
        _root.Children.Add(header);

        // ---- Row1：当前目标卡片 ----
        var card = new Border
        {
            Background = Theme.PanelB,
            BorderBrush = Theme.BorderB,
            BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(16),
            Padding = new Thickness(16, 14, 16, 14),
            Margin = new Thickness(0, 10, 0, 0)
        };
        var cardGrid = new Grid();
        cardGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        cardGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

        _picIcon = new Image
        {
            Width = 64,
            Height = 64,
            Stretch = Stretch.Uniform,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(0, 0, 16, 0)
        };
        RenderOptions.SetBitmapScalingMode(_picIcon, BitmapScalingMode.HighQuality);
        Grid.SetColumn(_picIcon, 0);
        cardGrid.Children.Add(_picIcon);

        var info = new Grid();
        info.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        info.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        info.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        info.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

        var nameRow = new Grid();
        nameRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        nameRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        _lblName = Tb("未检测到游戏进程", 17, Theme.TextB, FontWeights.SemiBold, TextTrimming.CharacterEllipsis);
        nameRow.Children.Add(_lblName);

        _badge = new Border
        {
            CornerRadius = new CornerRadius(10),
            Padding = new Thickness(9, 4, 9, 4),
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(8, 0, 0, 0),
            Visibility = Visibility.Collapsed
        };
        _badgeText = new TextBlock { FontSize = 11, FontWeight = FontWeights.SemiBold };
        _badge.Child = _badgeText;
        Grid.SetColumn(_badge, 1);
        nameRow.Children.Add(_badge);
        Grid.SetRow(nameRow, 0);
        info.Children.Add(nameRow);

        _lblMeta = Tb("请先启动游戏，或在下方列表中点击选择进程", 12.5, Theme.SubB, FontWeights.Normal, TextTrimming.CharacterEllipsis);
        _lblMeta.Margin = new Thickness(0, 5, 0, 0);
        _lblMeta.HorizontalAlignment = HorizontalAlignment.Left;
        Grid.SetRow(_lblMeta, 1);
        info.Children.Add(_lblMeta);

        _lblPath = Tb("", 11, Theme.MutedB, FontWeights.Normal, TextTrimming.CharacterEllipsis);
        _lblPath.Margin = new Thickness(0, 3, 0, 0);
        _lblPath.HorizontalAlignment = HorizontalAlignment.Left;
        Grid.SetRow(_lblPath, 2);
        info.Children.Add(_lblPath);

        Grid.SetColumn(info, 1);
        cardGrid.Children.Add(info);
        card.Child = cardGrid;
        Grid.SetRow(card, 1);
        _root.Children.Add(card);

        // ---- Row2：大按钮 ----
        _btnToggle = new FlatButton("冻结当前目标", Theme.Accent, Theme.AccentHover, Theme.AccentPressed, Theme.Disabled,
            Colors.White, Theme.Muted, 18, 21, FontWeights.Bold, new Thickness(0));
        _btnToggle.Height = 84;
        _btnToggle.Margin = new Thickness(0, 12, 0, 0);
        _btnToggle.Clicked += (_, __) => ToggleFridge();
        Grid.SetRow(_btnToggle, 2);
        _root.Children.Add(_btnToggle);

        // ---- Row3：列表头 ----
        var listHeader = new Grid { Margin = new Thickness(2, 12, 0, 0) };
        listHeader.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        listHeader.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        var listTitle = Tb("可冻结的进程 · 点一行或上下键选择", 12.5, Theme.SubB, FontWeights.Normal, TextTrimming.CharacterEllipsis);
        Grid.SetColumn(listTitle, 0);
        listHeader.Children.Add(listTitle);

        _btnRefresh = SmallButton("刷新", 30);
        _btnRefresh.Clicked += (_, __) => RefreshNow();
        Grid.SetColumn(_btnRefresh, 1);
        listHeader.Children.Add(_btnRefresh);
        Grid.SetRow(listHeader, 3);
        _root.Children.Add(listHeader);

        // ---- Row4：搜索框 ----
        var searchWrap = new Grid { Margin = new Thickness(0, 8, 0, 0) };
        _search = new System.Windows.Controls.TextBox { Height = 38 };
        var tbStyle = TryParseXaml(TextBoxStyleXaml) as Style;
        if (tbStyle != null) _search.Style = tbStyle;
        _search.TextChanged += (_, __) =>
        {
            _placeholder.Visibility = _search.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
            RebuildList();
        };
        searchWrap.Children.Add(_search);

        _placeholder = new TextBlock
        {
            Text = "搜索：进程名 / 窗口标题 / PID",
            FontSize = 12.5,
            Foreground = Theme.MutedB,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(14, 0, 0, 0),
            IsHitTestVisible = false
        };
        searchWrap.Children.Add(_placeholder);
        Grid.SetRow(searchWrap, 4);
        _root.Children.Add(searchWrap);

        // ---- Row5：进程列表 ----
        var listBorder = new Border
        {
            Background = Theme.PanelB,
            BorderBrush = Theme.BorderB,
            BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(14),
            Padding = new Thickness(4),
            Margin = new Thickness(0, 8, 0, 0)
        };
        var listGrid = new Grid();

        _lst = new ListBox
        {
            Background = Brushes.Transparent,
            BorderThickness = new Thickness(0),
            Foreground = Theme.TextB,
            SelectionMode = SelectionMode.Single,
            FocusVisualStyle = null
        };
        ScrollViewer.SetHorizontalScrollBarVisibility(_lst, ScrollBarVisibility.Disabled);
        ScrollViewer.SetVerticalScrollBarVisibility(_lst, ScrollBarVisibility.Auto);
        try
        {
            var cs = TryParseXaml(ItemContainerStyleXaml) as Style;
            if (cs != null) _lst.ItemContainerStyle = cs;
            var it = TryParseXaml(ItemTemplateXaml) as DataTemplate;
            if (it != null) _lst.ItemTemplate = it;
            var sb = TryParseXaml(ScrollBarStyleXaml);
            if (sb != null) _lst.Resources.Add(typeof(System.Windows.Controls.Primitives.ScrollBar), sb);
        }
        catch { }
        _lst.SelectionChanged += OnListSelectionChanged;
        _lst.MouseDoubleClick += (_, __) => { if (!_busy) ToggleFridge(); };
        listGrid.Children.Add(_lst);

        _lblEmpty = new TextBlock
        {
            Text = "没有发现可冻结的窗口进程\r\n请先启动游戏，再点「刷新」",
            FontSize = 12.5,
            Foreground = Theme.SubB,
            TextAlignment = TextAlignment.Center,
            TextWrapping = TextWrapping.Wrap,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
            IsHitTestVisible = false,
            Visibility = Visibility.Collapsed
        };
        listGrid.Children.Add(_lblEmpty);

        listBorder.Child = listGrid;
        Grid.SetRow(listBorder, 5);
        _root.Children.Add(listBorder);

        // ---- Row6：底部状态 / 热键 / 手柄提示 ----
        var footer = new StackPanel { Margin = new Thickness(2, 8, 2, 0) };
        _lblStatus = Tb("就绪", 12, Theme.SubB, FontWeights.Normal, TextTrimming.CharacterEllipsis);
        _lblStatus.VerticalAlignment = VerticalAlignment.Stretch;
        _lblStatus.TextWrapping = TextWrapping.NoWrap;
        footer.Children.Add(_lblStatus);

        var bottomRow = new Grid { Margin = new Thickness(0, 4, 0, 0) };
        bottomRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        bottomRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        bottomRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        var hotkeyStack = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        _lblHotkey = Tb("热键  Ctrl + Alt + F8", 12, Theme.TextB, FontWeights.SemiBold);
        hotkeyStack.Children.Add(_lblHotkey);
        _btnRecord = SmallButton("改热键", 28);
        _btnRecord.Margin = new Thickness(10, 0, 0, 0);
        _btnRecord.Clicked += (_, __) => ToggleRecord();
        hotkeyStack.Children.Add(_btnRecord);
        Grid.SetColumn(hotkeyStack, 0);
        bottomRow.Children.Add(hotkeyStack);

        var padHint = new TextBlock
        {
            Text = "手柄: A 冻结/解冻 · B 退出\r\nX 刷新 · Y 恢复自动识别",
            FontSize = 11,
            Foreground = Theme.MutedB,
            TextAlignment = TextAlignment.Right,
            LineHeight = 15,
            VerticalAlignment = VerticalAlignment.Center
        };
        Grid.SetColumn(padHint, 2);
        bottomRow.Children.Add(padHint);

        footer.Children.Add(bottomRow);
        Grid.SetRow(footer, 6);
        _root.Children.Add(footer);

        Content = _root;
    }

    /// <summary>按屏幕可用工作区做等比缩小，避免小屏掌机（如 1280x720 / 150%）放不下。</summary>
    private void ApplyFitScale()
    {
        try
        {
            Rect wa = SystemParameters.WorkArea;
            double baseW = 648, baseH = 654;
            double fit = Math.Min(1.0, Math.Min((wa.Width - 12) / baseW, (wa.Height - 40) / baseH));
            if (fit < 0.6) fit = 0.6;
            if (fit < 0.995)
            {
                _root.LayoutTransform = new ScaleTransform(fit, fit);
                Width = Math.Round(baseW * fit + 16);
                Height = Math.Round(baseH * fit + 40);
                MinWidth = Math.Round(baseW * 0.82 * fit + 16);
                MinHeight = Math.Round(baseH * 0.80 * fit + 40);
            }
        }
        catch { }
    }

    // ------------------------------------------------------------------ 生命周期

    private void OnSourceInitialized(object? sender, EventArgs e)
    {
        ApplyDarkTitleBar();
        EnsureHotkeySource();
    }

    /// <summary>Windows 10 2004+/11 的深色标题栏。</summary>
    private void ApplyDarkTitleBar()
    {
        try
        {
            IntPtr hwnd = new WindowInteropHelper(this).Handle;
            if (hwnd == IntPtr.Zero) return;
            int dark = 1;
            if (DwmSetWindowAttribute(hwnd, 20, ref dark, 4) != 0)
                DwmSetWindowAttribute(hwnd, 19, ref dark, 4);
        }
        catch { }
    }

    private HwndSource? _hotkeySource;

    /// <summary>
    /// 独立的隐藏窗口专门收全局热键 WM_HOTKEY，跟主窗口句柄解耦
    /// （主窗口任何状态变化都不影响热键）。
    /// </summary>
    private void EnsureHotkeySource()
    {
        if (_hotkeySource != null) return;
        try
        {
            var p = new HwndSourceParameters("GameFridgeHotkeySink")
            {
                Width = 0,
                Height = 0,
                PositionX = 0,
                PositionY = 0,
                WindowStyle = 0,
                ExtendedWindowStyle = 0x00000080 // WS_EX_TOOLWINDOW
            };
            _hotkeySource = new HwndSource(p);
            _hotkeySource.AddHook(WndProc);
        }
        catch { _hotkeySource = null; }
    }

    private IntPtr HotkeyHwnd
    {
        get
        {
            EnsureHotkeySource();
            return _hotkeySource != null ? _hotkeySource.Handle : IntPtr.Zero;
        }
    }

    private static string? _xamlErrorLogged;

    private static object? TryParseXaml(string xaml)
    {
        try
        {
            return XamlReader.Parse(xaml);
        }
        catch (Exception ex)
        {
            try
            {
                if (_xamlErrorLogged == null)
                {
                    _xamlErrorLogged = ex.GetType().Name + ": " + ex.Message;
                    string log = System.IO.Path.Combine(System.IO.Path.GetTempPath(), "GameFridge_xaml_error.txt");
                    System.IO.File.WriteAllText(log, _xamlErrorLogged + "\r\n\r\n" + xaml);
                }
            }
            catch { }
            return null;
        }
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        try
        {
            double d = VisualTreeHelper.GetDpi(this).DpiScaleX;
            _dpiScale = d > 0.1 ? d : 1.0;
        }
        catch { _dpiScale = 1.0; }

        ApplyHotkey();
        ScanAndRefresh();
        _scanTimer.Start();
        _padTimer.Start();
    }

    private void OnClosing(object? sender, CancelEventArgs e)
    {
        CleanupCore();
    }

    /// <summary>关机 / 注销时由 Application.SessionEnding 调用。</summary>
    public void OnSessionEnding()
    {
        CleanupCore();
    }

    private bool _cleanedUp;

    private void CleanupCore()
    {
        if (_cleanedUp) return;
        _cleanedUp = true;
        try { _scanTimer.Stop(); _padTimer.Stop(); } catch { }
        try { if (_hotkeySource != null) { UnregisterHotKey(_hotkeySource.Handle, HOTKEY_ID); _hotkeySource.Dispose(); _hotkeySource = null; } } catch { }
        try { Fridge.ThawAll(); } catch { }
    }

    private void ExitApp()
    {
        if (_recording) CancelRecord();
        Close();
    }

    // ------------------------------------------------------------------ 热键

    private void ApplyHotkey()
    {
        IntPtr hwnd = HotkeyHwnd;
        if (hwnd == IntPtr.Zero) return;
        try { UnregisterHotKey(hwnd, HOTKEY_ID); } catch { }
        bool ok = false;
        try { ok = RegisterHotKey(hwnd, HOTKEY_ID, _settings.Mods, _settings.Key); } catch { }
        _hotkeyOk = ok;
        _lblHotkey.Text = "热键  " + _settings.DisplayText;
        _lblHotkey.Foreground = ok ? Theme.TextB : Theme.DangerB;
        if (!ok)
        {
            SetStatus("热键 " + _settings.DisplayText + " 注册失败（可能被其它程序占用），点「改热键」更换", true, 8000);
        }
    }

    private void ToggleRecord()
    {
        if (_recording) { CancelRecord(); return; }
        _recording = true;
        try { UnregisterHotKey(HotkeyHwnd, HOTKEY_ID); } catch { }
        _hotkeyOk = false;
        _btnRecord.Text = "按键中…";
        SetStatus("请按下新组合键（必须含 Ctrl / Alt / Shift），Esc 取消", false, 0);
    }

    private void CancelRecord()
    {
        _recording = false;
        _btnRecord.Text = "改热键";
        ApplyHotkey();
        SetStatus("已取消修改热键", false, 2000);
    }

    private void HandleRecordKey(KeyEventArgs e)
    {
        Key key = e.Key == Key.System ? e.SystemKey : e.Key;
        ModifierKeys mods = Keyboard.Modifiers;

        if (key == Key.Escape && mods == ModifierKeys.None)
        {
            CancelRecord();
            return;
        }
        if (key == Key.LeftCtrl || key == Key.RightCtrl || key == Key.LeftAlt || key == Key.RightAlt ||
            key == Key.LeftShift || key == Key.RightShift || key == Key.LWin || key == Key.RWin ||
            key == Key.System || key == Key.None)
        {
            return;
        }
        if (mods == ModifierKeys.None)
        {
            SetStatus("热键必须包含至少一个修饰键（Ctrl / Alt / Shift）", true, 3000);
            return;
        }
        if (key == Key.F4 && mods == ModifierKeys.Alt) return;

        uint modsU = 0;
        if ((mods & ModifierKeys.Control) != 0) modsU |= HotkeyText.MOD_CONTROL;
        if ((mods & ModifierKeys.Alt) != 0) modsU |= HotkeyText.MOD_ALT;
        if ((mods & ModifierKeys.Shift) != 0) modsU |= HotkeyText.MOD_SHIFT;

        int vk = KeyInterop.VirtualKeyFromKey(key);
        if (vk <= 0) return;

        _settings.Mods = modsU;
        _settings.Key = (uint)vk;
        Settings.Save(_settings);
        _recording = false;
        _btnRecord.Text = "改热键";
        ApplyHotkey();
        SetStatus("热键已改为 " + _settings.DisplayText, false, 3000);
    }

    protected override void OnPreviewKeyDown(KeyEventArgs e)
    {
        base.OnPreviewKeyDown(e);
        if (e.Handled) return;

        if (_recording)
        {
            HandleRecordKey(e);
            e.Handled = true;
            return;
        }

        Key key = e.Key == Key.System ? e.SystemKey : e.Key;
        ModifierKeys mods = Keyboard.Modifiers;

        if (key == Key.Up || key == Key.Down)
        {
            if (!_search.IsKeyboardFocused && !_lst.IsKeyboardFocusWithin)
            {
                MoveSelection(key == Key.Up ? -1 : 1);
                e.Handled = true;
            }
            return;
        }

        if (mods == ModifierKeys.None)
        {
            if (key == Key.Enter)
            {
                if (_search.IsKeyboardFocused) { _lst.Focus(); e.Handled = true; return; }
                if (!_busy) { ToggleFridge(); e.Handled = true; }
                return;
            }
            if (key == Key.Escape)
            {
                if (_search.IsKeyboardFocused && _search.Text.Length > 0) { _search.Text = ""; e.Handled = true; return; }
                ExitApp();
                e.Handled = true;
                return;
            }
            if (key == Key.F5) { RefreshNow(); e.Handled = true; return; }
            if (key == Key.Oem2 && !_search.IsKeyboardFocused) { _search.Focus(); e.Handled = true; return; }
        }
    }

    private IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (msg == WM_HOTKEY && wParam.ToInt32() == HOTKEY_ID && !_recording)
        {
            handled = true;
            Dispatcher.BeginInvoke(new Action(ToggleFromHotkey));
        }
        return IntPtr.Zero;
    }

    private void ToggleFromHotkey()
    {
        if (_busy) return;
        FrozenRecord? rec = null;
        try { rec = Store.Prune(Store.Load()).FirstOrDefault(); } catch { }
        if (rec == null) ScanAndRefresh();
        ToggleFridge();
    }

    // ------------------------------------------------------------------ 手柄

    private void OnPadTick()
    {
        if (!IsActive)
        {
            _prevButtons = 0;
            _heldDir = 0;
            return;
        }

        PadState st;
        if (!XInput.TryReadAny(out st))
        {
            _prevButtons = 0;
            _heldDir = 0;
            return;
        }

        ushort b = st.Buttons;
        ushort pressed = (ushort)(b & ~_prevButtons);

        if ((pressed & 0x1000) != 0) OnPad(PadAction.A);
        if ((pressed & 0x2000) != 0) OnPad(PadAction.B);
        if ((pressed & 0x4000) != 0) OnPad(PadAction.X);
        if ((pressed & 0x8000) != 0) OnPad(PadAction.Y);
        if ((pressed & 0x0010) != 0) OnPad(PadAction.Start);
        if ((pressed & 0x0020) != 0) OnPad(PadAction.Back);

        int dir = 0;
        if ((b & 0x0001) != 0 || st.LeftY > 18000) dir = 1;
        else if ((b & 0x0002) != 0 || st.LeftY < -18000) dir = 2;
        else if ((b & 0x0004) != 0 || st.LeftX < -18000) dir = 3;
        else if ((b & 0x0008) != 0 || st.LeftX > 18000) dir = 4;

        DateTime now = DateTime.UtcNow;
        if (dir != 0)
        {
            bool fire = false;
            if (dir != _heldDir)
            {
                _heldDir = dir;
                _nextRepeat = now.AddMilliseconds(420);
                fire = true;
            }
            else if (now >= _nextRepeat)
            {
                _nextRepeat = now.AddMilliseconds(130);
                fire = true;
            }
            if (fire) OnPad(dir == 1 ? PadAction.Up : dir == 2 ? PadAction.Down : dir == 3 ? PadAction.Left : PadAction.Right);
        }
        else
        {
            _heldDir = 0;
        }

        _prevButtons = b;
    }

    private void OnPad(PadAction a)
    {
        switch (a)
        {
            case PadAction.Up: MoveSelection(-1); break;
            case PadAction.Down: MoveSelection(1); break;
            case PadAction.A: if (!_busy) ToggleFridge(); break;
            case PadAction.B: ExitApp(); break;
            case PadAction.X: RefreshNow(); break;
            case PadAction.Y: ClearManualPick(); break;
        }
    }

    private void ClearManualPick()
    {
        _manualPid = 0;
        ScanAndRefresh();
        SetStatus("已恢复自动识别（优先选当前前台的游戏）", false, 2500);
    }

    // ------------------------------------------------------------------ 扫描与目标选择

    private static bool IsLikelyGame(WindowEntry e)
    {
        if (e.Fullscreen) return true;
        if (NonGameNames.Contains(e.Name)) return false;
        return e.Ws >= 200L * 1024 * 1024;
    }

    private WindowEntry? FindLastTarget(List<WindowEntry> entries)
    {
        string lastName = _settings.LastTargetName ?? "";
        string lastPath = _settings.LastTargetPath ?? "";
        if (lastName.Length == 0 && lastPath.Length == 0) return null;

        WindowEntry? fallback = null;
        foreach (var e in entries)
        {
            if (lastPath.Length > 0 && string.Equals(e.ExePath, lastPath, StringComparison.OrdinalIgnoreCase)) return e;
            if (lastName.Length > 0 && string.Equals(e.Name, lastName, StringComparison.OrdinalIgnoreCase))
            {
                if (fallback == null) fallback = e;
            }
        }
        return fallback;
    }

    private void ScanAndRefresh()
    {
        List<WindowEntry> entries;
        try { entries = Native.ScanGameWindows(HiddenNames); }
        catch { entries = new List<WindowEntry>(); }
        _entries = entries;

        FrozenRecord? frozen = null;
        try { frozen = Store.Prune(Store.Load()).FirstOrDefault(); } catch { }

        if (_manualPid > 0 && !entries.Any(e => e.Pid == _manualPid))
            _manualPid = 0;

        if (frozen != null)
        {
            _targetPid = frozen.Pid;
        }
        else if (_manualPid > 0)
        {
            _targetPid = _manualPid;
        }
        else
        {
            WindowEntry? fg = entries.FirstOrDefault(e => e.IsForeground);
            if (fg != null && IsLikelyGame(fg))
            {
                _targetPid = fg.Pid;
            }
            else
            {
                WindowEntry? last = FindLastTarget(entries);
                if (last != null) _targetPid = last.Pid;
                else
                {
                    WindowEntry? likely = entries.FirstOrDefault(IsLikelyGame);
                    if (likely == null && entries.Count > 0) likely = entries[0];
                    _targetPid = likely != null ? likely.Pid : 0;
                }
            }
        }

        RebuildList();
        UpdateCard(entries, frozen);

        if (DateTime.UtcNow >= _statusExpire)
        {
            string defaultStatus = "就绪 · 可冻结进程 " + entries.Count + " 个";
            if (!_hotkeyOk && _hotkeySource != null) defaultStatus += " · 热键未注册";
            _lblStatus.Text = defaultStatus;
            _lblStatus.Foreground = Theme.SubB;
        }
    }

    private static bool Matches(WindowEntry e, string filter)
    {
        if (filter.Length == 0) return true;
        if (e.Name.IndexOf(filter, StringComparison.OrdinalIgnoreCase) >= 0) return true;
        if (e.Title.IndexOf(filter, StringComparison.OrdinalIgnoreCase) >= 0) return true;
        if (e.Pid.ToString().IndexOf(filter, StringComparison.OrdinalIgnoreCase) >= 0) return true;
        return false;
    }

    private string ComputeListSignature(List<WindowEntry> shown)
    {
        var sb = new System.Text.StringBuilder();
        sb.Append(_targetPid).Append('|').Append(_manualPid).Append('|');
        foreach (var e in shown)
        {
            sb.Append(e.Pid).Append(',').Append(e.Name).Append(',').Append(e.Title).Append(',')
              .Append(e.Ws / (8L * 1024 * 1024)).Append(',')
              .Append(e.Fullscreen ? '1' : '0').Append(e.IsForeground ? '1' : '0').Append(';');
        }
        return sb.ToString();
    }

    private RowVm BuildRow(WindowEntry e)
    {
        var vm = new RowVm
        {
            Pid = e.Pid,
            Entry = e,
            Icon = AppIcons.FromExe(e.ExePath, IconPx(34)),
            Title = string.IsNullOrWhiteSpace(e.Title) ? e.Name : e.Title,
            Sub = e.Name + "  ·  PID " + e.Pid + "  ·  " + FormatBytes(e.Ws)
        };

        string chip = "";
        Color bg = Theme.ChipBlueBg;
        Color fg = Theme.ChipBlueFg;

        if (e.Pid == _targetPid)
        {
            bool fgAuto = e.IsForeground && _manualPid == 0;
            chip = fgAuto ? "当前前台" : "已选";
            bg = fgAuto ? Theme.ChipGreenBg : Theme.ChipBlueBg;
            fg = fgAuto ? Theme.ChipGreenFg : Theme.ChipBlueFg;
        }
        else if (e.IsForeground)
        {
            chip = "前台";
            bg = Theme.ChipGreenBg;
            fg = Theme.ChipGreenFg;
        }
        else if (e.Fullscreen)
        {
            chip = "全屏";
        }

        if (chip.Length > 0)
        {
            vm.Chip = chip;
            vm.ChipBg = Theme.Brush(bg);
            vm.ChipFg = Theme.Brush(fg);
            vm.ChipVis = Visibility.Visible;
        }
        return vm;
    }

    private void RebuildList()
    {
        string filter = _search.Text.Trim();
        var shown = new List<WindowEntry>();
        foreach (var e in _entries) if (Matches(e, filter)) shown.Add(e);

        string sig = ComputeListSignature(shown);
        if (sig == _lastListSig)
        {
            _lblEmpty.Visibility = shown.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
            return;
        }
        _lastListSig = sig;

        var rows = new List<RowVm>(shown.Count);
        int selIdx = -1;
        for (int i = 0; i < shown.Count; i++)
        {
            rows.Add(BuildRow(shown[i]));
            if (shown[i].Pid == _targetPid) selIdx = i;
        }

        _suppressSel = true;
        try
        {
            _lst.ItemsSource = rows;
            _lst.SelectedIndex = selIdx;
            if (selIdx >= 0) _lst.ScrollIntoView(rows[selIdx]);
        }
        catch { }
        finally { _suppressSel = false; }

        _lblEmpty.Visibility = shown.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        _lblEmpty.Text = _entries.Count == 0
            ? "没有发现可冻结的窗口进程\r\n请先启动游戏，再点右上角「刷新」"
            : "没有匹配的进程\r\n请修改搜索关键字";
    }

    private void OnListSelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_suppressSel) return;
        var vm = _lst.SelectedItem as RowVm;
        if (vm == null) return;
        if (vm.Pid != _manualPid || _targetPid != vm.Pid)
        {
            _manualPid = vm.Pid;
            _targetPid = vm.Pid;
            string title = string.IsNullOrWhiteSpace(vm.Entry.Title) ? vm.Entry.Name : vm.Entry.Title;
            Dispatcher.BeginInvoke(new Action(() =>
            {
                ScanAndRefresh();
                SetStatus("已选定「" + title + "」（按 Y 恢复自动识别）", false, 2500);
            }));
        }
    }

    private void MoveSelection(int delta)
    {
        int count = _lst.Items.Count;
        if (count == 0) return;
        int cur = _lst.SelectedIndex;
        int next;
        if (cur < 0) next = delta > 0 ? 0 : count - 1;
        else next = Math.Max(0, Math.Min(count - 1, cur + delta));
        if (next == cur) return;
        _lst.SelectedIndex = next;
        try { _lst.ScrollIntoView(_lst.SelectedItem); } catch { }
    }

    // ------------------------------------------------------------------ 界面刷新

    private void RefreshNow()
    {
        ScanAndRefresh();
        SetStatus("已刷新", false, 1500);
    }

    private void SetStatus(string text, bool error, int holdMs)
    {
        _lblStatus.Text = text;
        _lblStatus.Foreground = error ? Theme.DangerB : Theme.SubB;
        _statusExpire = holdMs <= 0 ? DateTime.MaxValue : DateTime.UtcNow.AddMilliseconds(holdMs);
    }

    private void ShowBadge(string text, Color bg, Color fg)
    {
        _badge.Visibility = Visibility.Visible;
        _badgeText.Text = text;
        _badgeText.Foreground = Theme.Brush(fg);
        _badge.Background = Theme.Brush(bg);
    }

    private void HideBadge()
    {
        _badge.Visibility = Visibility.Collapsed;
    }

    private void UpdateCard(List<WindowEntry> entries, FrozenRecord? frozen)
    {
        if (frozen != null)
        {
            WindowEntry? live = entries.FirstOrDefault(e => e.Pid == frozen.Pid);
            string path = frozen.ExePath ?? "";
            if (path.Length == 0 && live != null) path = live.ExePath;

            _lblName.Text = string.IsNullOrWhiteSpace(frozen.DisplayName) ? frozen.ProcessName : frozen.DisplayName;
            _lblName.ToolTip = _lblName.Text;

            long ws = 0;
            try { using (var pr = Process.GetProcessById(frozen.Pid)) { ws = pr.WorkingSet64; } } catch { }
            int mins = (int)Math.Max(0, (DateTime.UtcNow - frozen.FrozenAtUtc).TotalMinutes);

            _lblMeta.Text = "PID " + frozen.Pid + "  ·  当前工作集 " + FormatBytes(ws) +
                            "  ·  已冻结 " + mins + " 分钟  ·  已释放 " + frozen.ReleasedRamMb + " MB";
            _lblPath.Text = path.Length > 0 ? path : "（进程已退出或路径不可读）";
            _lblPath.ToolTip = _lblPath.Text;
            _picIcon.Source = AppIcons.FromExe(path, IconPx(64));

            ShowBadge("已冻结", Theme.ChipBlueBg, Theme.ChipBlueFg);
            _btnToggle.Text = _busy ? "正在解冻…" : "解冻并恢复";
            _btnToggle.SetColors(Theme.Green, Theme.GreenHover, Theme.GreenPressed);
            _btnToggle.SetActive(!_busy);
            return;
        }

        _btnToggle.Text = _busy ? "正在冻结…" : "冻结当前目标";
        _btnToggle.SetColors(Theme.Accent, Theme.AccentHover, Theme.AccentPressed);
        _btnToggle.SetActive(!_busy && _targetPid > 0);

        WindowEntry? target = entries.FirstOrDefault(e => e.Pid == _targetPid);
        if (target == null)
        {
            _lblName.Text = "未检测到游戏进程";
            _lblName.ToolTip = null;
            _lblMeta.Text = "请先启动游戏，或在下方列表中点击选择进程";
            _lblPath.Text = "";
            _lblPath.ToolTip = null;
            _picIcon.Source = null;
            HideBadge();
            return;
        }

        _lblName.Text = string.IsNullOrWhiteSpace(target.Title) ? target.Name : target.Title;
        _lblName.ToolTip = _lblName.Text;
        _lblMeta.Text = "PID " + target.Pid + "  ·  工作集 " + FormatBytes(target.Ws) +
                        (target.Fullscreen ? "  ·  全屏" : "  ·  窗口") +
                        (target.IsForeground ? "  ·  当前前台" : "  ·  后台");
        _lblPath.Text = target.ExePath;
        _lblPath.ToolTip = target.ExePath;
        _picIcon.Source = AppIcons.FromExe(target.ExePath, IconPx(64));

        if (_manualPid == target.Pid && _manualPid > 0)
            ShowBadge("手动选定", Theme.ChipOrangeBg, Theme.ChipOrangeFg);
        else if (target.IsForeground)
            ShowBadge("当前前台", Theme.ChipGreenBg, Theme.ChipGreenFg);
        else if (target.Fullscreen)
            ShowBadge("全屏窗口", Theme.ChipGreenBg, Theme.ChipGreenFg);
        else
            ShowBadge("自动选择", Theme.ChipBlueBg, Theme.ChipBlueFg);
    }

    // ------------------------------------------------------------------ 冻结 / 解冻

    private void PostUi(Action action)
    {
        try
        {
            if (!Dispatcher.HasShutdownStarted) Dispatcher.BeginInvoke(action);
        }
        catch { }
    }

    private void ToggleFridge()
    {
        if (_busy) return;

        FrozenRecord? rec = null;
        try { rec = Store.Prune(Store.Load()).FirstOrDefault(); } catch { }

        if (rec != null)
        {
            FrozenRecord frozenRec = rec;
            _busy = true;
            UpdateCard(_entries, frozenRec);
            SetStatus("正在解冻…", false, 0);
            Task.Run(() =>
            {
                bool ok = false;
                try { ok = Fridge.Thaw(frozenRec, true); } catch { }
                string msg = ok
                    ? "已解冻"
                    : "解冻失败：进程可能已退出，或需要管理员权限";
                PostUi(() =>
                {
                    _busy = false;
                    if (ok) SetStatus(msg, false, 3000);
                    else SetStatus(msg, true, 5000);
                    ScanAndRefresh();
                });
            });
            return;
        }

        WindowEntry? target = _entries.FirstOrDefault(e => e.Pid == _targetPid);
        if (target == null)
        {
            SetStatus("没有可冻结的进程：请先启动游戏，或在下方的列表中点击选择", true, 3500);
            return;
        }

        int pid = target.Pid;
        string name = target.Name;
        string path = target.ExePath;
        string title = string.IsNullOrWhiteSpace(target.Title) ? target.Name : target.Title;

        _busy = true;
        UpdateCard(_entries, null);
        SetStatus("正在冻结…", false, 0);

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
            catch (Exception ex)
            {
                msg = ex.Message;
            }

            PostUi(() =>
            {
                if (ok)
                {
                    _settings.LastTargetName = name;
                    _settings.LastTargetPath = path;
                    Settings.Save(_settings);
                }

                _busy = false;
                if (ok)
                {
                    SetStatus("已冻结「" + title + "」：" + msg, false, 4000);
                }
                else
                {
                    SetStatus("冻结失败：" + msg, true, 5000);
                }
                ScanAndRefresh();
            });
        });
    }
}