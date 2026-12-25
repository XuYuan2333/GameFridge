using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Media;
using GameToolbox.Limiter;

namespace GameToolbox.UI;

/// <summary>帧率锁定页：目标 + 目标帧率（步进 / 预设）+ 引擎选择 + 开启/关闭。</summary>
internal sealed class LimiterPage : ToolPage
{
    public override string Id => "limiter";
    public override string Title => "帧率锁定";
    public override string Subtitle => "把游戏帧率稳定锁定在目标值，降低掌机功耗、发热和风扇噪音";
    public override string IconName => "gauge";
    public override string PadYHint => "切换引擎";

    private TextBlock _targetTitle = null!;
    private TextBlock _targetSub = null!;
    private Border _glyphBox = null!;
    private readonly Border _glyphHost = new() { Width = 20, Height = 20, VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center };
    private Border _chip = null!;
    private TextBlock _chipText = null!;
    private FlatButton _btnChange = null!;

    private TextBlock _fpsNum = null!;
    private TextBlock _measured = null!;
    private FlatButton _btnMinus = null!;
    private FlatButton _btnPlus = null!;
    private readonly List<TileButton> _tiles = new();
    private SegmentedControl _seg = null!;
    private TextBlock _engineDesc = null!;
    private Border _banner = null!;
    private TextBlock _bannerText = null!;
    private Border _bannerIcon = null!;
    private FlatButton _stopOtherBtn = null!;
    private FlatButton _toggleBtn = null!;
    private readonly List<IFocusable> _focusables = new();
    private string _lastSig = "";
    private string _lastBannerSig = "";
    private string _lastMeasuredText = "";

    public override IFocusable? DefaultFocus => _toggleBtn;

    protected override FrameworkElement BuildCore()
    {
        var root = new Grid();
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        root.Children.Add(BuildHeader());

        var body = new StackPanel { Margin = new Thickness(0, 10, 0, 0) };
        var scroll = new ScrollViewer
        {
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            Focusable = false,
            Padding = new Thickness(0, 0, 2, 0),
            Content = body
        };
        Grid.SetRow(scroll, 1);
        root.Children.Add(scroll);

        // ---- 目标卡片 ----
        _targetTitle = Theme.T("", 16.5, Theme.Text, bold: true);
        _targetSub = Theme.T("", 11.2, Theme.Text2);
        _targetSub.Margin = new Thickness(0, 2, 0, 0);
        var targetCaption = Theme.T("锁帧目标", 10.5, Theme.Text3, semiBold: true);
        var tTexts = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(11, 0, 10, 0) };
        tTexts.Children.Add(targetCaption);
        tTexts.Children.Add(_targetTitle);
        tTexts.Children.Add(_targetSub);

        _glyphBox = new Border
        {
            Width = 42,
            Height = 42,
            CornerRadius = new CornerRadius(12),
            Background = Theme.BlueBg,
            VerticalAlignment = VerticalAlignment.Center,
            Child = _glyphHost
        };

        _chip = new Border
        {
            CornerRadius = new CornerRadius(999),
            Padding = new Thickness(10, 4, 10, 4),
            VerticalAlignment = VerticalAlignment.Center,
            Visibility = Visibility.Collapsed,
            Margin = new Thickness(0, 0, 8, 0)
        };
        _chipText = new TextBlock { FontSize = 11.5, FontWeight = FontWeights.SemiBold };
        _chip.Child = _chipText;

        _btnChange = new FlatButton("更换目标", "tune", ButtonTone.Ghost, 38, 12.5);
        _btnChange.Padding = new Thickness(12, 0, 12, 0);
        _btnChange.Activated += OnChangeTarget;

        var right = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        right.Children.Add(_chip);
        right.Children.Add(_btnChange);

        var targetGrid = new Grid();
        targetGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        targetGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        targetGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        targetGrid.Children.Add(_glyphBox);
        Grid.SetColumn(tTexts, 1);
        targetGrid.Children.Add(tTexts);
        Grid.SetColumn(right, 2);
        targetGrid.Children.Add(right);
        var targetCard = Theme.CardBox(targetGrid, new Thickness(14, 9, 12, 9));
        body.Children.Add(targetCard);

        // ---- 帧率 + 预设 ----
        var main = new Grid { Margin = new Thickness(0, 8, 0, 0) };
        main.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.04, GridUnitType.Star) });
        main.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(0.96, GridUnitType.Star) });

        // 左：目标帧率
        _fpsNum = new TextBlock
        {
            Text = "60",
            FontSize = 48,
            FontWeight = FontWeights.Bold,
            Foreground = Theme.Text,
            VerticalAlignment = VerticalAlignment.Center,
            LineHeight = 50,
            LineStackingStrategy = LineStackingStrategy.BlockLineHeight
        };
        var fpsUnit = new TextBlock
        {
            Text = "FPS",
            FontSize = 13.5,
            FontWeight = FontWeights.SemiBold,
            Foreground = Theme.Text2,
            VerticalAlignment = VerticalAlignment.Bottom,
            Margin = new Thickness(7, 0, 0, 10)
        };
        var fpsRow = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            HorizontalAlignment = HorizontalAlignment.Center,
            Margin = new Thickness(0, 2, 0, 4)
        };
        fpsRow.Children.Add(_fpsNum);
        fpsRow.Children.Add(fpsUnit);

        _btnMinus = new FlatButton("− 1", null, ButtonTone.Ghost, 42, 14);
        _btnMinus.Margin = new Thickness(0, 0, 4, 0);
        _btnMinus.Activated += () => Ctx.Limiter.SetTargetFps(Ctx.Limiter.TargetFps - 1);
        _btnPlus = new FlatButton("+ 1", null, ButtonTone.Ghost, 42, 14);
        _btnPlus.Margin = new Thickness(4, 0, 0, 0);
        _btnPlus.Activated += () => Ctx.Limiter.SetTargetFps(Ctx.Limiter.TargetFps + 1);

        var stepGrid = new Grid();
        stepGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        stepGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        stepGrid.Children.Add(_btnMinus);
        Grid.SetColumn(_btnPlus, 1);
        stepGrid.Children.Add(_btnPlus);

        var fpsCaptionRow = new Grid();
        fpsCaptionRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        fpsCaptionRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        fpsCaptionRow.Children.Add(Theme.T("目标帧率", 11.5, Theme.Text3, semiBold: true));
        _measured = new TextBlock
        {
            FontSize = 11.5,
            FontWeight = FontWeights.SemiBold,
            Foreground = Theme.Green,
            HorizontalAlignment = HorizontalAlignment.Right,
            VerticalAlignment = VerticalAlignment.Center,
            TextTrimming = TextTrimming.CharacterEllipsis,
            Visibility = Visibility.Collapsed
        };
        Grid.SetColumn(_measured, 1);
        fpsCaptionRow.Children.Add(_measured);

        var fpsStack = new StackPanel();
        fpsStack.Children.Add(fpsCaptionRow);
        fpsStack.Children.Add(fpsRow);
        fpsStack.Children.Add(stepGrid);
        var hint = Theme.T("范围 10–240 FPS · 按住可连续调整", 11, Theme.Text3);
        hint.Margin = new Thickness(0, 6, 0, 0);
        hint.HorizontalAlignment = HorizontalAlignment.Center;
        fpsStack.Children.Add(hint);
        var fpsCard = Theme.CardBox(fpsStack, new Thickness(14, 10, 14, 10));
        fpsCard.Margin = new Thickness(0, 0, 5, 0);
        main.Children.Add(fpsCard);

        // 右：常用预设
        var presetCaption = Theme.T("常用预设", 11.5, Theme.Text3, semiBold: true);
        var presetGrid = new UniformGrid { Rows = 2, Columns = 3, Margin = new Thickness(0, 7, 0, 0) };
        int[] presets = FrameLimitService.Presets;
        foreach (int fps in presets)
        {
            var tile = new TileButton(fps, () => Ctx.Limiter.SetTargetFps(fps));
            tile.Margin = new Thickness(3);
            tile.MinHeight = 52;
            _tiles.Add(tile);
            presetGrid.Children.Add(tile);
        }
        var presetStack = new StackPanel();
        presetStack.Children.Add(presetCaption);
        presetStack.Children.Add(presetGrid);
        var presetCard = Theme.CardBox(presetStack, new Thickness(13, 10, 13, 10));
        presetCard.Margin = new Thickness(5, 0, 0, 0);
        Grid.SetColumn(presetCard, 1);
        main.Children.Add(presetCard);

        body.Children.Add(main);

        // ---- 引擎卡片 ----
        _engineDesc = new TextBlock
        {
            FontSize = 11.2,
            Foreground = Theme.Text2,
            TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(0, 2, 0, 0),
            LineHeight = 16
        };
        var engineLeft = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 10, 0) };
        engineLeft.Children.Add(Theme.T("锁帧引擎", 11.5, Theme.Text3, semiBold: true));
        engineLeft.Children.Add(_engineDesc);

        _seg = new SegmentedControl { Width = 296, VerticalAlignment = VerticalAlignment.Center };
        _seg.AddOption("内置引擎", "免安装 · D3D11 / D3D9");
        _seg.AddOption("RTSS", "需安装 · 兼容 Vulkan / OpenGL");
        _seg.SelectionChanged += index =>
        {
            Ctx.Limiter.SetBackend(index == 1 ? LimitBackend.Rtss : LimitBackend.BuiltIn);
            UpdateView();
        };

        var engineGrid = new Grid();
        engineGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        engineGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        engineGrid.Children.Add(engineLeft);
        Grid.SetColumn(_seg, 1);
        engineGrid.Children.Add(_seg);
        var engineCard = Theme.CardBox(engineGrid, new Thickness(14, 9, 12, 9));
        engineCard.Margin = new Thickness(0, 8, 0, 0);
        body.Children.Add(engineCard);

        // ---- 提示条 ----
        _bannerIcon = new Border { Width = 16, Height = 16, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 2, 8, 0) };
        _bannerText = new TextBlock { FontSize = 12, TextWrapping = TextWrapping.Wrap, LineHeight = 18 };
        var bannerRow = new DockPanel();
        DockPanel.SetDock(_bannerIcon, Dock.Left);
        bannerRow.Children.Add(_bannerIcon);
        bannerRow.Children.Add(_bannerText);
        _banner = new Border
        {
            CornerRadius = new CornerRadius(10),
            BorderThickness = new Thickness(1.5),
            Padding = new Thickness(12, 8, 12, 8),
            Margin = new Thickness(0, 8, 0, 0),
            Child = bannerRow,
            Visibility = Visibility.Collapsed
        };
        body.Children.Add(_banner);

        // ---- 大开关按钮 ----
        _toggleBtn = new FlatButton("开启锁帧", "lock", ButtonTone.Primary, 58, 17);
        _toggleBtn.Margin = new Thickness(0, 9, 0, 0);
        _toggleBtn.Activated += () => Ctx.Limiter.ToggleFor(Ctx.Monitor.Target);
        body.Children.Add(_toggleBtn);

        _stopOtherBtn = new FlatButton("关闭正在进行的锁帧", "stop", ButtonTone.Danger, 38, 12.5);
        _stopOtherBtn.Margin = new Thickness(0, 6, 0, 0);
        _stopOtherBtn.Visibility = Visibility.Collapsed;
        _stopOtherBtn.Activated += () =>
        {
            if (Ctx.Limiter.Active) Ctx.Limiter.ToggleFor(null); // 有 Active 时 ToggleFor 会走关闭逻辑
        };
        body.Children.Add(_stopOtherBtn);

        _focusables.AddRange(new IFocusable[] { _btnChange, _btnMinus, _btnPlus });
        foreach (var t in _tiles) _focusables.Add(t);
        _focusables.AddRange(_seg.Buttons);
        _focusables.Add(_stopOtherBtn);
        _focusables.Add(_toggleBtn);

        Ctx.Monitor.Changed += UpdateView;
        Ctx.Limiter.Changed += UpdateView;

        UpdateView();
        return root;
    }

    public override List<IFocusable> GetFocusables() => _focusables;

    public override void OnShown() => UpdateView();

    public override void OnRefresh()
    {
        Ctx.Monitor.Refresh(true);
        UpdateView();
    }

    public override void OnPadY()
    {
        var next = Ctx.Limiter.Backend == LimitBackend.BuiltIn ? LimitBackend.Rtss : LimitBackend.BuiltIn;
        Ctx.Limiter.SetBackend(next);
        Ctx.Notify("锁帧引擎已切换为「" + (next == LimitBackend.Rtss ? "RTSS" : "内置引擎") + "」", false);
        UpdateView();
    }

    public override void OnTick()
    {
        UpdateView();
        UpdateMeasured();
    }

    private void OnChangeTarget()
    {
        if (Ctx.ShowProcessPicker == null) return;
        Ctx.ShowProcessPicker(Ctx.Monitor.TargetPid, pid =>
        {
            var e = Ctx.Monitor.Entries.FirstOrDefault(x => x.Pid == pid);
            if (e == null) return;
            Ctx.Monitor.SelectManual(pid);
            Ctx.Monitor.RememberTarget(e);
            string name = string.IsNullOrWhiteSpace(e.Title) ? e.Name : e.Title;
            Ctx.Notify("锁帧目标已切换为「" + name + "」", false);
            UpdateView();
        });
    }

    // ------------------------------------------------------------ 视图更新

    private void UpdateView()
    {
        var mon = Ctx.Monitor;
        var lim = Ctx.Limiter;
        WindowEntry? target = mon.Target;
        FrozenRecord? frozen = mon.Frozen;

        string tTitle, tSub;
        if (target != null)
        {
            tTitle = string.IsNullOrWhiteSpace(target.Title) ? target.Name : target.Title;
            tSub = target.Name + "  ·  PID " + target.Pid + "  ·  " + (target.Ws / (1024L * 1024L)) + " MB";
        }
        else
        {
            tTitle = "未选择锁帧目标";
            tSub = frozen != null
                ? "这个游戏正在冰箱里冻结着，请先解冻再锁帧"
                : "启动游戏后会自动识别，也可以点右侧「更换目标」手动选择";
        }

        string sig = tTitle + "|" + tSub + "|" + lim.TargetFps + "|" + lim.Backend + "|" + lim.Active + ":" + lim.ActivePid + ":" + lim.ActiveTitle +
                     "|" + lim.Busy + lim.BusyText + "|" + lim.LastError + "|" + lim.Notice + "|" +
                     RtssLimiter.Installed + "|" + (target != null) + "|" + (frozen != null);
        if (sig == _lastSig) return;
        _lastSig = sig;

        // 目标卡
        _targetTitle.Text = tTitle;
        _targetTitle.Foreground = target == null ? Theme.Text2 : Theme.Text;
        _targetSub.Text = tSub;
        if (target != null)
        {
            _glyphBox.Background = Theme.BlueBg;
            _glyphHost.Child = Icons.Get("gauge", Theme.B("#8FBBFF"), 20);
        }
        else
        {
            _glyphBox.Background = Theme.B("#151C28");
            _glyphHost.Child = Icons.Get("gauge", Theme.Text3, 20);
        }

        // 状态 chip
        if (lim.Busy)
        {
            _chip.Visibility = Visibility.Visible;
            _chip.Background = Theme.AmberBg;
            _chipText.Foreground = Theme.Amber;
            _chipText.Text = "启动中…";
        }
        else if (lim.Active)
        {
            _chip.Visibility = Visibility.Visible;
            _chip.Background = Theme.GreenBg;
            _chipText.Foreground = Theme.Green;
            _chipText.Text = "锁帧中 · " + lim.TargetFps + " FPS";
        }
        else
        {
            _chip.Visibility = Visibility.Collapsed;
        }

        // 帧率数字 & 预设选中
        _fpsNum.Text = lim.TargetFps.ToString();
        foreach (var t in _tiles) t.SetSelected(t.Fps == lim.TargetFps);

        // 引擎
        _seg.Select(lim.Backend == LimitBackend.Rtss ? 1 : 0, false);
        if (lim.Backend == LimitBackend.BuiltIn)
        {
            _engineDesc.Text = "免安装 Present 钩子（D3D11 / D3D9）。注入到游戏进程内改写交换链；Vulkan / OpenGL 游戏请切到 RTSS。";
            _seg.Buttons[1].ToolTip = RtssLimiter.Installed ? "" : "未检测到 RTSS";
        }
        else
        {
            string ver = RtssLimiter.Installed ? ("已检测到 RTSS " + (RtssLimiter.VersionText ?? "")).Trim() : "未检测到 RTSS，请先安装（MSI Afterburner / RTSS 独立版）";
            _engineDesc.Text = ver + "。修改 RTSS 全局帧率上限，兼容 Vulkan / OpenGL；RTSS 需先于游戏启动。";
        }

        // 提示条
        UpdateBanner(target, frozen, lim);

        // 大开关按钮
        if (lim.Busy)
        {
            _toggleBtn.SetText(lim.BusyText, "gauge");
            _toggleBtn.SetTone(ButtonTone.Ghost);
        }
        else if (lim.Active && (target == null || lim.ActivePid == target.Pid))
        {
            _toggleBtn.SetText("关闭锁帧", "stop");
            _toggleBtn.SetTone(ButtonTone.Success);
        }
        else if (lim.Active)
        {
            _toggleBtn.SetText("改锁到当前目标（" + lim.TargetFps + " FPS）", "lock");
            _toggleBtn.SetTone(ButtonTone.BlueGhost);
        }
        else
        {
            _toggleBtn.SetText("开启锁帧 · 锁定到 " + lim.TargetFps + " FPS", "lock");
            _toggleBtn.SetTone(ButtonTone.Primary);
        }

        // 锁着别的目标时的单独关闭按钮
        bool other = lim.Active && target != null && target.Pid != lim.ActivePid && !lim.Busy;
        _stopOtherBtn.Visibility = other ? Visibility.Visible : Visibility.Collapsed;
        if (other)
        {
            string activeName = lim.ActiveTitle.Length > 0 ? lim.ActiveTitle : lim.ActiveProcName;
            _stopOtherBtn.SetText("关闭「" + activeName + "」的锁帧", "stop");
        }

        UpdateMeasured();
        if (Ctx.IsCurrent(this)) Ctx.Focus.Refresh();
    }

    private void UpdateBanner(WindowEntry? target, FrozenRecord? frozen, FrameLimitService lim)
    {
        string text;
        bool error = false;

        string? anti = (target != null && lim.Backend == LimitBackend.BuiltIn) ? lim.GetAntiCheatHit(target) : null;

        if (!string.IsNullOrEmpty(lim.LastError))
        {
            text = lim.LastError;
            error = true;
        }
        else if (!string.IsNullOrEmpty(lim.Notice))
        {
            text = lim.Notice;
        }
        else if (anti != null && !(lim.Active && target != null && lim.ActivePid == target.Pid) && !(frozen != null && frozen.Pid == target.Pid))
        {
            text = "检测到反作弊特征（" + anti + "）：内置引擎不会注入该游戏以保证账号安全，请改用 RTSS 引擎或在游戏内置画面设置里限制帧率。";
        }
        else
        {
            if (_banner.Visibility != Visibility.Collapsed)
            {
                _banner.Visibility = Visibility.Collapsed;
                _lastBannerSig = "";
            }
            return;
        }

        string sig = (error ? "E|" : "W|") + text;
        if (sig == _lastBannerSig) return;
        _lastBannerSig = sig;

        _banner.Visibility = Visibility.Visible;
        _banner.Background = error ? Theme.RedBg : Theme.AmberBg;
        _banner.BorderBrush = error ? Theme.B("#5C2E35") : Theme.B("#5A4718");
        _bannerText.Foreground = error ? Theme.B("#FFB3B3") : Theme.B("#F5CE7A");
        _bannerText.Text = text;
        _bannerIcon.Child = Icons.Get("info", error ? Theme.Red : Theme.Amber, 15);
    }

    private void UpdateMeasured()
    {
        var lim = Ctx.Limiter;
        string text = "";
        if (lim.Active)
        {
            if (lim.Backend == LimitBackend.BuiltIn)
                text = "实测 " + lim.MeasuredFps.ToString("0.0") + " FPS";
            else
                text = "RTSS 限帧中 · 游戏内 OSD 查看帧率";
        }
        if (text == _lastMeasuredText) return;
        _lastMeasuredText = text;

        if (text.Length == 0)
        {
            _measured.Visibility = Visibility.Collapsed;
        }
        else
        {
            _measured.Visibility = Visibility.Visible;
            _measured.Text = text;
            _measured.Foreground = lim.Active ? Theme.Green : Theme.Text3;
        }
    }
}