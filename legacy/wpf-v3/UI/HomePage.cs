using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace GameToolbox.UI;

/// <summary>总览页：当前游戏大卡片 + 两个快捷操作 + 工具入口。</summary>
internal sealed class HomePage : ToolPage
{
    public override string Id => "home";
    public override string Title => "总览";
    public override string Subtitle => "当前游戏状态与快捷操作，掌机上一键完成";
    public override string IconName => "home";
    public override string PadYHint => "刷新";

    private readonly List<IFocusable> _focusables = new();
    private TextBlock _heroTitle = null!;
    private TextBlock _heroSub = null!;
    private StackPanel _chips = null!;
    private Border _glyphBox = null!;
    private readonly Border _glyphHost = new() { Width = 30, Height = 30, VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center };
    private FlatButton _btnFreeze = null!;
    private FlatButton _btnLimit = null!;
    private EntryCardButton _entryFridge = null!;
    private EntryCardButton _entryLimiter = null!;
    private string _lastSig = "";

    protected override FrameworkElement BuildCore()
    {
        var root = new Grid();
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); // header
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });

        root.Children.Add(BuildHeader());

        var body = new StackPanel { Margin = new Thickness(0, 14, 0, 0) };
        Grid.SetRow(body, 1);
        root.Children.Add(body);

        // ---- 当前目标卡片 ----
        _heroTitle = Theme.T("", 23, Theme.Text, bold: true);
        _heroTitle.Margin = new Thickness(0, 3, 0, 0);
        _heroSub = Theme.T("", 12.5, Theme.Text2);
        _heroSub.Margin = new Thickness(0, 5, 0, 0);
        _chips = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 10, 0, 0) };

        var left = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        left.Children.Add(Theme.T("当前目标", 11.5, Theme.Text3, semiBold: true));
        left.Children.Add(_heroTitle);
        left.Children.Add(_heroSub);
        left.Children.Add(_chips);

        _glyphBox = new Border
        {
            Width = 66,
            Height = 66,
            CornerRadius = new CornerRadius(17),
            Background = Theme.BlueBg,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(16, 0, 0, 0),
            Child = _glyphHost
        };

        var heroGrid = new Grid();
        heroGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        heroGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        heroGrid.Children.Add(left);
        Grid.SetColumn(_glyphBox, 1);
        heroGrid.Children.Add(_glyphBox);

        var hero = Theme.CardBox(heroGrid, new Thickness(22, 16, 20, 16));
        body.Children.Add(hero);

        // ---- 两个快捷按钮 ----
        _btnFreeze = new FlatButton("冻结游戏", "snow", ButtonTone.Ghost, 54, 15.5);
        _btnFreeze.Margin = new Thickness(0, 0, 6, 0);
        _btnFreeze.Activated += () => Ctx.Fridge.ToggleFor(Ctx.Monitor.Target);
        _btnLimit = new FlatButton("锁定帧率", "gauge", ButtonTone.BlueGhost, 54, 15.5);
        _btnLimit.Margin = new Thickness(6, 0, 0, 0);
        _btnLimit.Activated += () => Ctx.Limiter.ToggleFor(Ctx.Monitor.Target);

        var actions = new Grid { Margin = new Thickness(0, 12, 0, 0) };
        actions.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        actions.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        actions.Children.Add(_btnFreeze);
        Grid.SetColumn(_btnLimit, 1);
        actions.Children.Add(_btnLimit);
        body.Children.Add(actions);

        // ---- 工具入口 ----
        var sec = Theme.T("工具箱", 12.5, Theme.Text3, semiBold: true);
        sec.Margin = new Thickness(2, 16, 0, 8);
        body.Children.Add(sec);

        _entryFridge = new EntryCardButton("snow", Theme.B("#8FBBFF"), Theme.BlueBg, "游戏冰箱",
            "冻结游戏，释放内存与 GPU", 94);
        _entryFridge.Margin = new Thickness(0, 0, 6, 0);
        _entryFridge.Activated += () => Ctx.Navigate("fridge");

        _entryLimiter = new EntryCardButton("gauge", Theme.Green, Theme.GreenBg, "帧率锁定",
            "锁定帧率，降温省电更安静", 94);
        _entryLimiter.Margin = new Thickness(6, 0, 0, 0);
        _entryLimiter.Activated += () => Ctx.Navigate("limiter");

        var entries = new Grid();
        entries.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        entries.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        entries.Children.Add(_entryFridge);
        Grid.SetColumn(_entryLimiter, 1);
        entries.Children.Add(_entryLimiter);
        body.Children.Add(entries);

        // ---- 后续功能占位 ----
        var more = new Border
        {
            Background = Theme.B("#0F141D"),
            CornerRadius = new CornerRadius(10),
            Padding = new Thickness(12, 8, 12, 8),
            Margin = new Thickness(0, 12, 0, 0)
        };
        var moreRow = new StackPanel { Orientation = Orientation.Horizontal };
        moreRow.Children.Add(Icons.Get("extension", Theme.Text3, 14));
        var moreText = Theme.T("更多工具（性能模式 / 功耗 / 风扇曲线…）规划中：页面已模块化，后续功能即插即用", 12, Theme.Text3);
        moreText.Margin = new Thickness(8, 0, 0, 0);
        moreText.TextTrimming = TextTrimming.CharacterEllipsis;
        moreRow.Children.Add(moreText);
        more.Child = moreRow;
        body.Children.Add(more);

        _focusables.AddRange(new IFocusable[] { _btnFreeze, _btnLimit, _entryFridge, _entryLimiter });

        Ctx.Monitor.Changed += UpdateView;
        Ctx.Fridge.Changed += UpdateView;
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

    public override void OnPadY() => OnRefresh();

    public override void OnTick() => UpdateView();

    private void UpdateView()
    {
        var mon = Ctx.Monitor;
        WindowEntry? target = mon.Target;
        FrozenRecord? frozen = mon.Frozen;
        var lim = Ctx.Limiter;

        string title;
        string sub;
        if (frozen != null)
        {
            title = string.IsNullOrWhiteSpace(frozen.DisplayName) ? frozen.ProcessName : frozen.DisplayName;
            sub = frozen.ProcessName + "  ·  PID " + frozen.Pid +
                  (frozen.ReleasedRamMb > 0 ? "  ·  已释放 " + frozen.ReleasedRamMb + " MB" : "  ·  已冻结");
        }
        else if (target != null)
        {
            title = string.IsNullOrWhiteSpace(target.Title) ? target.Name : target.Title;
            sub = target.Name + "  ·  PID " + target.Pid + "  ·  " + (target.Ws / (1024L * 1024L)) + " MB";
        }
        else
        {
            title = "未检测到游戏窗口";
            sub = "启动游戏后回到这里；也可以在「游戏冰箱」里手动选定目标";
        }

        string sig = title + "|" + sub + "|" + frozen?.Pid + "|" + lim.Active + ":" + lim.ActivePid + ":" + lim.TargetFps + ":" + lim.Busy + lim.BusyText +
                     "|" + Ctx.Fridge.Busy + Ctx.Fridge.BusyText + "|" + Ctx.Settings.LimitFps + "|" + lim.Backend;
        if (sig != _lastSig)
        {
            _lastSig = sig;
            _heroTitle.Text = title;
            _heroSub.Text = sub;
            _heroTitle.Foreground = (frozen == null && target == null) ? Theme.Text2 : Theme.Text;
            RebuildChips(target, frozen, lim);
            UpdateGlyph(target, frozen, lim);
        }

        // 按钮文案 / 色调
        if (Ctx.Fridge.Busy)
        {
            _btnFreeze.SetText(Ctx.Fridge.BusyText, "snow");
            _btnFreeze.SetTone(ButtonTone.Ghost);
        }
        else if (frozen != null)
        {
            _btnFreeze.SetText("解冻游戏 · 回到游戏", "play");
            _btnFreeze.SetTone(ButtonTone.Success);
        }
        else
        {
            _btnFreeze.SetText("冻结游戏 · 释放内存", "snow");
            _btnFreeze.SetTone(ButtonTone.Ghost);
        }

        if (lim.Busy)
        {
            _btnLimit.SetText(lim.BusyText, "gauge");
            _btnLimit.SetTone(ButtonTone.Ghost);
        }
        else if (lim.Active && (target == null || lim.ActivePid == target.Pid))
        {
            _btnLimit.SetText("关闭锁帧", "stop");
            _btnLimit.SetTone(ButtonTone.Success);
        }
        else if (lim.Active)
        {
            _btnLimit.SetText("改锁到当前目标", "lock");
            _btnLimit.SetTone(ButtonTone.BlueGhost);
        }
        else
        {
            _btnLimit.SetText("锁定 " + lim.TargetFps + " 帧", "lock");
            _btnLimit.SetTone(ButtonTone.BlueGhost);
        }
    }

    private void RebuildChips(WindowEntry? target, FrozenRecord? frozen, Limiter.FrameLimitService lim)
    {
        _chips.Children.Clear();
        if (frozen != null)
        {
            var p = Theme.Pill("已冻结", Theme.AmberBg, Theme.Amber);
            p.Margin = new Thickness(0, 0, 6, 0);
            _chips.Children.Add(p);
        }
        if (lim.Active)
        {
            var p = Theme.Pill("锁帧中 · " + lim.TargetFps + " FPS", Theme.GreenBg, Theme.Green);
            p.Margin = new Thickness(0, 0, 6, 0);
            _chips.Children.Add(p);
        }
        if (target != null && frozen == null)
        {
            var p = Theme.Pill("运行中", Theme.BlueBg, Theme.B("#8FBBFF"));
            p.Margin = new Thickness(0, 0, 6, 0);
            _chips.Children.Add(p);
        }
        if (_chips.Children.Count == 0 && frozen == null && target == null && !lim.Active)
        {
            _chips.Children.Add(Theme.Pill("等待游戏启动", Theme.B("#151C28"), Theme.Text3));
        }
    }

    private void UpdateGlyph(WindowEntry? target, FrozenRecord? frozen, Limiter.FrameLimitService lim)
    {
        if (frozen != null)
        {
            _glyphBox.Background = Theme.AmberBg;
            _glyphHost.Child = Icons.Get("snow", Theme.Amber, 30);
        }
        else if (lim.Active && (target == null || lim.ActivePid == target.Pid))
        {
            _glyphBox.Background = Theme.GreenBg;
            _glyphHost.Child = Icons.Get("gauge", Theme.Green, 30);
        }
        else
        {
            _glyphBox.Background = Theme.BlueBg;
            _glyphHost.Child = Icons.Get("gamepad", Theme.B("#8FBBFF"), 30);
        }
    }
}