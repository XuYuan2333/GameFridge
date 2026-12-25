using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace GameToolbox.UI;

/// <summary>游戏冰箱页：选定目标窗口 → 冻结（静音 / 最小化 / 裁剪工作集）/ 解冻。</summary>
internal sealed class FridgePage : ToolPage
{
    public override string Id => "fridge";
    public override string Title => "游戏冰箱";
    public override string Subtitle => "把游戏冻结进冰箱：暂停进程、释放内存与 GPU 占用，解冻后接着玩";
    public override string IconName => "snow";
    public override string PadYHint => "恢复自动识别";

    private TextBlock _targetCaption = null!;
    private TextBlock _targetTitle = null!;
    private TextBlock _targetSub = null!;
    private Border _badge = null!;
    private TextBlock _badgeText = null!;
    private Border _glyphBox = null!;
    private readonly Border _glyphHost = new() { Width = 22, Height = 22, VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center };
    private FlatButton _bigBtn = null!;
    private SearchBox _search = null!;
    private FlatButton _btnAuto = null!;
    private FlatButton _btnRefresh = null!;
    private StackPanel _listPanel = null!;
    private ScrollViewer _scroll = null!;
    private TextBlock _empty = null!;
    private readonly List<ProcessRow> _rows = new();
    private readonly List<IFocusable> _baseFocus = new();
    private string _lastListSig = "";
    private string _lastCardSig = "";

    protected override FrameworkElement BuildCore()
    {
        var root = new Grid();
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });

        root.Children.Add(BuildHeader());

        // ---- 当前目标卡片 ----
        _targetCaption = Theme.T("当前目标", 11, Theme.Text3, semiBold: true);
        _targetTitle = Theme.T("", 17.5, Theme.Text, bold: true);
        _targetTitle.Margin = new Thickness(0, 2, 0, 0);
        _targetSub = Theme.T("", 11.5, Theme.Text2);
        _targetSub.Margin = new Thickness(0, 2, 0, 0);
        var texts = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(12, 0, 10, 0) };
        texts.Children.Add(_targetCaption);
        texts.Children.Add(_targetTitle);
        texts.Children.Add(_targetSub);

        _glyphBox = new Border
        {
            Width = 48,
            Height = 48,
            CornerRadius = new CornerRadius(13),
            Background = Theme.BlueBg,
            VerticalAlignment = VerticalAlignment.Center,
            Child = _glyphHost
        };
        _badge = new Border
        {
            CornerRadius = new CornerRadius(999),
            Padding = new Thickness(10, 4, 10, 4),
            VerticalAlignment = VerticalAlignment.Center,
            Visibility = Visibility.Collapsed
        };
        _badgeText = new TextBlock { FontSize = 11.5, FontWeight = FontWeights.SemiBold };
        _badge.Child = _badgeText;

        var cardGrid = new Grid();
        cardGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        cardGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        cardGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        cardGrid.Children.Add(_glyphBox);
        Grid.SetColumn(texts, 1);
        cardGrid.Children.Add(texts);
        Grid.SetColumn(_badge, 2);
        cardGrid.Children.Add(_badge);

        var card = Theme.CardBox(cardGrid, new Thickness(16, 12, 16, 12));
        card.Margin = new Thickness(0, 12, 0, 0);
        Grid.SetRow(card, 1);
        root.Children.Add(card);

        // ---- 大按钮 ----
        _bigBtn = new FlatButton("冻结游戏 · 释放内存", "snow", ButtonTone.Primary, 70, 18.5);
        _bigBtn.Margin = new Thickness(0, 10, 0, 0);
        _bigBtn.Activated += () => Ctx.Fridge.ToggleFor(Ctx.Monitor.Target);
        Grid.SetRow(_bigBtn, 2);
        root.Children.Add(_bigBtn);

        // ---- 搜索 + 按钮行 ----
        _search = new SearchBox();
        _search.TextChanged2 += _ => RebuildListIfNeeded(force: true);
        _search.Submitted += () =>
        {
            if (_rows.Count > 0) Ctx.Focus.Focus(_rows[0]);
            else Ctx.Focus.Focus(_btnRefresh);
        };
        _search.RequestFocus = sb => Ctx.Focus.Focus(sb);

        _btnAuto = new FlatButton("自动识别", "tune", ButtonTone.Ghost, 44, 13);
        _btnAuto.Margin = new Thickness(8, 0, 0, 0);
        _btnAuto.Activated += () =>
        {
            Ctx.Monitor.ClearManual();
            Ctx.Notify("已恢复自动识别目标", false);
        };

        _btnRefresh = new FlatButton("刷新", "refresh", ButtonTone.Ghost, 44, 13);
        _btnRefresh.Margin = new Thickness(8, 0, 0, 0);
        _btnRefresh.Activated += OnRefresh;

        var searchRow = new Grid { Margin = new Thickness(0, 10, 0, 0) };
        searchRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        searchRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        searchRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        searchRow.Children.Add(_search);
        Grid.SetColumn(_btnAuto, 1);
        searchRow.Children.Add(_btnAuto);
        Grid.SetColumn(_btnRefresh, 2);
        searchRow.Children.Add(_btnRefresh);
        Grid.SetRow(searchRow, 3);
        root.Children.Add(searchRow);

        // ---- 进程列表 ----
        _listPanel = new StackPanel();
        _scroll = new ScrollViewer
        {
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            Focusable = false,
            Padding = new Thickness(0, 0, 2, 0),
            Content = _listPanel
        };
        _empty = new TextBlock
        {
            Text = "没有可冻结的窗口\n请先启动游戏，再按 X 刷新",
            FontSize = 13,
            Foreground = Theme.Text2,
            TextAlignment = TextAlignment.Center,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
            LineHeight = 24
        };
        var listGrid = new Grid();
        listGrid.Children.Add(_scroll);
        listGrid.Children.Add(_empty);
        var listCard = new Border
        {
            Background = Theme.Card,
            BorderBrush = Theme.Border,
            BorderThickness = new Thickness(1.5),
            CornerRadius = new CornerRadius(14),
            Padding = new Thickness(8, 8, 6, 4),
            Margin = new Thickness(0, 10, 0, 0),
            Child = listGrid
        };
        Grid.SetRow(listCard, 4);
        root.Children.Add(listCard);

        _baseFocus.AddRange(new IFocusable[] { _bigBtn, _search, _btnAuto, _btnRefresh });

        Ctx.Monitor.Changed += OnMonitorChanged;
        Ctx.Fridge.Changed += OnMonitorChanged;
        Ctx.Limiter.Changed += OnMonitorChanged;

        UpdateAll(forceList: true);
        return root;
    }

    public override List<IFocusable> GetFocusables()
    {
        var list = new List<IFocusable>(_baseFocus.Count + _rows.Count);
        list.AddRange(_baseFocus);
        list.AddRange(_rows);
        return list;
    }

    public override void OnShown()
    {
        UpdateAll(forceList: true);
    }

    public override void OnRefresh()
    {
        Ctx.Monitor.Refresh(true);
        UpdateAll(forceList: true);
    }

    public override void OnPadY()
    {
        Ctx.Monitor.ClearManual();
        Ctx.Notify("已恢复自动识别目标", false);
    }

    public override void OnTick()
    {
        UpdateAll(forceList: false);
    }

    private void OnMonitorChanged() => UpdateAll(forceList: false);

    // ------------------------------------------------------------ 视图更新

    private void UpdateAll(bool forceList)
    {
        UpdateTargetCard();
        UpdateBigButton();
        RebuildListIfNeeded(forceList);
    }

    private void UpdateTargetCard()
    {
        var mon = Ctx.Monitor;
        WindowEntry? target = mon.Target;
        FrozenRecord? frozen = mon.Frozen;

        string title, sub, badge;
        Brush badgeBg = Theme.BlueSoft, badgeFg = Theme.B("#9CC2FF");
        bool showBadge = true;

        if (frozen != null)
        {
            title = string.IsNullOrWhiteSpace(frozen.DisplayName) ? frozen.ProcessName : frozen.DisplayName;
            sub = frozen.ProcessName + "  ·  PID " + frozen.Pid +
                  (frozen.ReleasedRamMb > 0 ? "  ·  已释放 " + frozen.ReleasedRamMb + " MB" : "  ·  已冻结");
            badge = "已冻结";
            badgeBg = Theme.AmberBg;
            badgeFg = Theme.Amber;
        }
        else if (target != null)
        {
            title = string.IsNullOrWhiteSpace(target.Title) ? target.Name : target.Title;
            sub = target.Name + "  ·  PID " + target.Pid + "  ·  " + (target.Ws / (1024L * 1024L)) + " MB";
            if (mon.ManualPid == target.Pid) { badge = "手动选定"; badgeBg = Theme.PurpleBg; badgeFg = Theme.Purple; }
            else if (target.IsForeground) { badge = "当前前台"; badgeBg = Theme.GreenBg; badgeFg = Theme.Green; }
            else if (target.Fullscreen) { badge = "全屏窗口"; badgeBg = Theme.GreenBg; badgeFg = Theme.Green; }
            else { badge = "自动选择"; badgeBg = Theme.BlueSoft; badgeFg = Theme.B("#9CC2FF"); }
        }
        else
        {
            title = "未检测到游戏窗口";
            sub = "启动游戏后按 X 刷新，或在下方列表中选定目标";
            badge = "";
            showBadge = false;
        }

        string sig = title + "|" + sub + "|" + badge + "|" + (frozen != null);
        if (sig == _lastCardSig) return;
        _lastCardSig = sig;

        _targetTitle.Text = title;
        _targetTitle.Foreground = target == null && frozen == null ? Theme.Text2 : Theme.Text;
        _targetSub.Text = sub;
        _badge.Visibility = showBadge ? Visibility.Visible : Visibility.Collapsed;
        if (showBadge)
        {
            _badge.Background = badgeBg;
            _badgeText.Text = badge;
            _badgeText.Foreground = badgeFg;
        }
        if (frozen != null)
        {
            _glyphBox.Background = Theme.AmberBg;
            _glyphHost.Child = Icons.Get("snow", Theme.Amber, 22);
        }
        else
        {
            _glyphBox.Background = Theme.BlueBg;
            _glyphHost.Child = Icons.Get("gamepad", Theme.B("#8FBBFF"), 22);
        }
    }

    private void UpdateBigButton()
    {
        if (Ctx.Fridge.Busy)
        {
            _bigBtn.SetText(Ctx.Fridge.BusyText, "snow");
            _bigBtn.SetTone(ButtonTone.Ghost);
        }
        else if (Ctx.Monitor.Frozen != null)
        {
            _bigBtn.SetText("解冻游戏 · 回到游戏", "play");
            _bigBtn.SetTone(ButtonTone.Success);
        }
        else
        {
            _bigBtn.SetText("冻结游戏 · 释放内存", "snow");
            _bigBtn.SetTone(ButtonTone.Primary);
        }
    }

    private string ComputeListSignature()
    {
        var mon = Ctx.Monitor;
        var lim = Ctx.Limiter;
        var sb = new System.Text.StringBuilder();
        sb.Append(_search.Text).Append('|').Append(mon.TargetPid).Append('|').Append(mon.ManualPid).Append('|')
          .Append(mon.Frozen?.Pid ?? 0).Append('|').Append(lim.Active ? lim.ActivePid : 0).Append('|');
        foreach (var e in mon.Entries)
        {
            sb.Append(e.Pid).Append(',').Append(e.Ws / (32L * 1024 * 1024)).Append(',')
              .Append(e.IsForeground ? '1' : '0').Append(e.Fullscreen ? '1' : '0').Append(',')
              .Append(e.Title).Append(';');
        }
        return sb.ToString();
    }

    private void RebuildListIfNeeded(bool force)
    {
        if (!force && ComputeListSignature() == _lastListSig) return;
        _lastListSig = ComputeListSignature();
        RebuildList();
    }

    private void RebuildList()
    {
        var mon = Ctx.Monitor;
        var lim = Ctx.Limiter;
        string q = _search.Text.Trim();
        var filtered = mon.Entries.Where(e => GameMonitor.Matches(e, q)).ToList();

        _listPanel.Children.Clear();
        _rows.Clear();

        foreach (var e in filtered)
        {
            string chip = "";
            Brush bg = Brushes.Transparent, fg = Theme.Text;
            if (mon.Frozen != null && mon.Frozen.Pid == e.Pid)
            {
                chip = "已冻结"; bg = Theme.AmberBg; fg = Theme.Amber;
            }
            else if (lim.Active && lim.ActivePid == e.Pid)
            {
                chip = "锁帧中"; bg = Theme.GreenBg; fg = Theme.Green;
            }
            else if (e.Pid == mon.TargetPid)
            {
                if (mon.ManualPid == e.Pid) { chip = "手动选定"; bg = Theme.PurpleBg; fg = Theme.Purple; }
                else if (e.IsForeground) { chip = "当前前台"; bg = Theme.GreenBg; fg = Theme.Green; }
                else { chip = "当前目标"; bg = Theme.BlueSoft; fg = Theme.B("#9CC2FF"); }
            }

            var row = new ProcessRow(e, null, chip, bg, fg, e.Pid == mon.TargetPid);
            row.Activated += () => OnRowActivated(row.Entry);
            _rows.Add(row);
            _listPanel.Children.Add(row);
        }

        bool empty = filtered.Count == 0;
        _empty.Visibility = empty ? Visibility.Visible : Visibility.Collapsed;
        _scroll.Visibility = empty ? Visibility.Collapsed : Visibility.Visible;
        _empty.Text = q.Length > 0
            ? "没有匹配「" + q + "」的窗口\n换个关键词，或按 B 清空搜索"
            : "没有可冻结的窗口\n请先启动游戏，再按 X 刷新";

        if (Ctx.IsCurrent(this)) Ctx.Focus.Refresh();
    }

    private void OnRowActivated(WindowEntry entry)
    {
        Ctx.Monitor.SelectManual(entry.Pid);
        Ctx.Monitor.RememberTarget(entry);
        string name = string.IsNullOrWhiteSpace(entry.Title) ? entry.Name : entry.Title;
        Ctx.Notify("已选定「" + name + "」作为当前目标", false);
    }
}