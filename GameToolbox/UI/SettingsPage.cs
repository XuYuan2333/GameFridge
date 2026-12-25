using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace GameToolbox.UI;

/// <summary>设置页：全局热键录制、锁帧记忆开关、数据目录、关于与退出。</summary>
internal sealed class SettingsPage : ToolPage
{
    public override string Id => "settings";
    public override string Title => "设置";
    public override string Subtitle => "全局热键、锁帧记忆与关于";
    public override string IconName => "settings";

    private HotkeyRow _rowFreeze = null!;
    private HotkeyRow _rowLimit = null!;
    private ToggleSwitch _toggleRemember = null!;
    private FlatButton _btnOpenDir = null!;
    private FlatButton _btnExit = null!;
    private readonly List<IFocusable> _focusables = new();
    private HotkeyRow? _recordingRow;

    public override IFocusable? DefaultFocus => _rowFreeze;
    public bool IsRecording => _recordingRow != null;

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

        // ---- 全局热键 ----
        body.Children.Add(SectionLabel("全局热键", "在游戏里也能按，用来快速冻结 / 开关锁帧"));

        _rowFreeze = new HotkeyRow("snow", "冻结 / 解冻游戏", "对当前目标执行游戏冰箱的冻结或解冻", Ctx.FreezeHotkeyText);
        _rowFreeze.RecordRequested += () => BeginRecord(_rowFreeze);
        body.Children.Add(_rowFreeze);

        _rowLimit = new HotkeyRow("gauge", "开启 / 关闭锁帧", "按当前目标与帧率快速开关帧率锁定", Ctx.LimitHotkeyText);
        _rowLimit.Margin = new Thickness(0, 7, 0, 0);
        _rowLimit.RecordRequested += () => BeginRecord(_rowLimit);
        body.Children.Add(_rowLimit);

        // ---- 帧率锁定 ----
        body.Children.Add(SectionLabel("帧率锁定", ""));
        _toggleRemember = new ToggleSwitch("记住上次锁定的游戏",
            "开启后：该游戏下次运行时自动恢复锁帧与帧率；退出工具箱时会关闭当前锁帧，下次打开时若游戏还在运行也会自动恢复。");
        _toggleRemember.SetOn(Ctx.Settings.LimitRemember);
        _toggleRemember.Toggled += on =>
        {
            Ctx.Limiter.SetRemember(on);
            Ctx.Notify(on ? "已开启：自动恢复上次的锁帧" : "已关闭：不再自动恢复锁帧", false);
        };
        body.Children.Add(_toggleRemember);

        // ---- 数据目录 ----
        body.Children.Add(SectionLabel("数据", ""));
        var dirTitle = Theme.T("数据目录", 14.5, Theme.Text, semiBold: true);
        var dirPath = Theme.T(AppPaths.DataDir, 11.5, Theme.Text2);
        dirPath.FontFamily = new FontFamily("Consolas, Segoe UI");
        dirPath.Margin = new Thickness(0, 3, 8, 0);
        var dirTexts = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        dirTexts.Children.Add(dirTitle);
        dirTexts.Children.Add(dirPath);
        _btnOpenDir = new FlatButton("打开数据目录", "folder", ButtonTone.Ghost, 40, 13);
        _btnOpenDir.Activated += OpenDataDir;
        var dirGrid = new Grid();
        dirGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        dirGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        dirGrid.Children.Add(dirTexts);
        Grid.SetColumn(_btnOpenDir, 1);
        dirGrid.Children.Add(_btnOpenDir);
        body.Children.Add(Theme.CardBox(dirGrid, new Thickness(16, 10, 12, 10)));

        // ---- 关于 ----
        body.Children.Add(SectionLabel("关于", ""));
        var glyph = new Border
        {
            Width = 42,
            Height = 42,
            CornerRadius = new CornerRadius(12),
            Background = Theme.PurpleBg,
            VerticalAlignment = VerticalAlignment.Center,
            Child = Icons.Get("extension", Theme.Purple, 22)
        };
        var appName = Theme.T("GameToolbox 游戏工具箱", 16, Theme.Text, bold: true);
        var appVer = Theme.T("v3.0.0  ·  由 GameFridge 游戏冰箱重构而来  ·  单文件绿色版", 11.5, Theme.Text2);
        appVer.Margin = new Thickness(0, 3, 0, 0);
        var appTexts = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(12, 0, 0, 0) };
        appTexts.Children.Add(appName);
        appTexts.Children.Add(appVer);
        var appRow = new StackPanel { Orientation = Orientation.Horizontal };
        appRow.Children.Add(glyph);
        appRow.Children.Add(appTexts);

        var desc = new TextBlock
        {
            Text = "保留游戏冰箱（冻结进程、静音、最小化、裁剪工作集释放内存），新增帧率锁定（内置 Present 钩子引擎 + RTSS 后端）。" +
                   "界面按 Win 掌机触屏与手柄优化：方向键 / 左摇杆移动焦点，A 确认，B 返回，LB / RB 切换页面，X 刷新，Y 页面功能。",
            FontSize = 12.3,
            Foreground = Theme.Text2,
            TextWrapping = TextWrapping.Wrap,
            LineHeight = 19,
            Margin = new Thickness(0, 11, 0, 0)
        };
        var license = new TextBlock
        {
            Text = "开源协议 GPL-3.0  ·  冻结逻辑参考 HaloDeck（GPL-3.0）  ·  帧率锁定思路参考 Handheld Companion / RTSS",
            FontSize = 11,
            Foreground = Theme.Text3,
            TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(0, 8, 0, 0)
        };
        var aboutStack = new StackPanel();
        aboutStack.Children.Add(appRow);
        aboutStack.Children.Add(desc);
        aboutStack.Children.Add(license);
        body.Children.Add(Theme.CardBox(aboutStack, new Thickness(17, 14, 17, 14)));

        // ---- 退出 ----
        _btnExit = new FlatButton("退出工具箱", "power", ButtonTone.Danger, 46, 14.5);
        _btnExit.Width = 200;
        _btnExit.HorizontalAlignment = HorizontalAlignment.Left;
        _btnExit.Margin = new Thickness(0, 12, 0, 4);
        _btnExit.Activated += () => Ctx.RequestExit();
        body.Children.Add(_btnExit);

        _focusables.AddRange(new IFocusable[] { _rowFreeze, _rowLimit, _toggleRemember, _btnOpenDir, _btnExit });

        UpdateHotkeyTexts();
        return root;
    }

    public override List<IFocusable> GetFocusables() => _focusables;

    public override void OnShown()
    {
        UpdateHotkeyTexts();
        _toggleRemember.SetOn(Ctx.Settings.LimitRemember);
    }

    public override void OnHidden()
    {
        if (_recordingRow != null) CancelRecord();
    }

    public override void OnRefresh() => OnShown();

    private static FrameworkElement SectionLabel(string title, string sub)
    {
        var sp = new StackPanel { Margin = new Thickness(2, 14, 0, 8) };
        sp.Children.Add(Theme.T(title, 12.5, Theme.Text3, semiBold: true));
        if (sub.Length > 0)
        {
            var s = Theme.T(sub, 11, Theme.Text3);
            s.Margin = new Thickness(0, 2, 0, 0);
            sp.Children.Add(s);
        }
        return sp;
    }

    private void UpdateHotkeyTexts()
    {
        if (_rowFreeze != null && _recordingRow != _rowFreeze) _rowFreeze.SetCombo(Ctx.FreezeHotkeyText);
        if (_rowLimit != null && _recordingRow != _rowLimit) _rowLimit.SetCombo(Ctx.LimitHotkeyText);
    }

    // ------------------------------------------------------------ 热键录制

    private void BeginRecord(HotkeyRow row)
    {
        if (_recordingRow != null) CancelRecord();
        _recordingRow = row;
        row.SetRecording();
        Ctx.HotkeyRecordingChanged?.Invoke(true);
    }

    private void CancelRecord()
    {
        if (_recordingRow == null) return;
        var row = _recordingRow;
        _recordingRow = null;
        row.SetCombo(row == _rowFreeze ? Ctx.FreezeHotkeyText : Ctx.LimitHotkeyText);
        Ctx.HotkeyRecordingChanged?.Invoke(false);
    }

    /// <summary>主窗口 PreviewKeyDown 优先交给设置页：录制中则吃掉按键。</summary>
    public bool HandleKeyCapture(KeyEventArgs e)
    {
        if (_recordingRow == null) return false;

        Key key = e.Key == Key.System ? e.SystemKey : e.Key;

        // 纯修饰键：静默忽略，继续等待
        if (key == Key.LeftCtrl || key == Key.RightCtrl || key == Key.LeftAlt || key == Key.RightAlt ||
            key == Key.LeftShift || key == Key.RightShift || key == Key.LWin || key == Key.RWin ||
            key == Key.None)
        {
            e.Handled = true;
            return true;
        }

        e.Handled = true;
        if (key == Key.Escape)
        {
            CancelRecord();
            return true;
        }

        int vk = 0;
        try { vk = KeyInterop.VirtualKeyFromKey(key); } catch { vk = 0; }

        bool isFunc = vk >= 0x70 && vk <= 0x87;
        bool isLetter = vk >= 0x41 && vk <= 0x5A;
        bool isDigit = vk >= 0x30 && vk <= 0x39;
        bool isSpace = vk == 0x20;
        bool isNum = vk >= 0x60 && vk <= 0x69;
        if (!(isFunc || isLetter || isDigit || isSpace || isNum))
        {
            Ctx.Notify("该按键不支持：可用 F1–F12、字母、数字、空格或小键盘数字", true);
            return true;
        }

        uint mods = 0;
        ModifierKeys m = Keyboard.Modifiers;
        if ((m & ModifierKeys.Control) != 0) mods |= HotkeyText.MOD_CONTROL;
        if ((m & ModifierKeys.Alt) != 0) mods |= HotkeyText.MOD_ALT;
        if ((m & ModifierKeys.Shift) != 0) mods |= HotkeyText.MOD_SHIFT;

        if (!isFunc && mods == 0)
        {
            Ctx.Notify("该按键需要搭配 Ctrl / Alt / Shift（F1–F12 可以直接设置）", true);
            return true;
        }

        bool isFreeze = _recordingRow == _rowFreeze;
        var row = _recordingRow;
        _recordingRow = null;

        if (isFreeze)
        {
            Ctx.Settings.FreezeMods = mods;
            Ctx.Settings.FreezeKey = (uint)vk;
        }
        else
        {
            Ctx.Settings.LimitMods = mods;
            Ctx.Settings.LimitKey = (uint)vk;
        }
        Settings.Save(Ctx.Settings);

        string combo = isFreeze ? Ctx.FreezeHotkeyText : Ctx.LimitHotkeyText;
        row.SetCombo(combo);

        Ctx.HotkeyRecordingChanged?.Invoke(false);
        Ctx.HotkeysChanged?.Invoke();
        bool ok = isFreeze ? Ctx.FreezeHotkeyOk : Ctx.LimitHotkeyOk;
        Ctx.Notify(ok ? "已设置热键：" + combo : "已保存热键 " + combo + "，但该组合已被其他程序占用，注册失败", !ok);
        return true;
    }

    private void OpenDataDir()
    {
        try
        {
            Directory.CreateDirectory(AppPaths.DataDir);
            Process.Start(new ProcessStartInfo("explorer.exe", "\"" + AppPaths.DataDir + "\"") { UseShellExecute = true });
        }
        catch (Exception ex)
        {
            Ctx.Notify("打开数据目录失败：" + ex.Message, true);
        }
    }
}