using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace GameToolbox.UI;

/// <summary>所有可聚焦控件的基类：统一 1.5px 描边 + 聚焦高亮边框 + 蓝色外发光。</summary>
internal class FocusableBorder : Border, IFocusable
{
    protected bool IsFocusedVisual;
    protected Brush NormalBgBrush = Brushes.Transparent;
    protected Brush NormalBorderBrush = Theme.Border;
    protected Brush FocusBgBrush = Theme.CardHover;
    protected double FocusGlowOpacity = 1;

    public event Action? Activated;

    public FrameworkElement Element => this;
    public virtual bool CanFocus => IsVisible && IsEnabled && Visibility == Visibility.Visible && ActualWidth > 0;

    protected void InitFrame(Brush bg, Brush border, double thickness = 1.5, double corner = 12)
    {
        NormalBgBrush = bg;
        NormalBorderBrush = border;
        Background = bg;
        BorderBrush = border;
        BorderThickness = new Thickness(thickness);
        CornerRadius = new CornerRadius(corner);
        SnapsToDevicePixels = true;
        Focusable = false;
    }

    public virtual void SetFocused(bool focused)
    {
        IsFocusedVisual = focused;
        ApplyVisual();
    }

    protected virtual void ApplyVisual()
    {
        if (IsFocusedVisual)
        {
            BorderBrush = Theme.FocusBorder;
            Background = FocusBgBrush ?? NormalBgBrush;
            Effect = Theme.FocusGlow();
        }
        else
        {
            BorderBrush = NormalBorderBrush;
            Background = NormalBgBrush;
            Effect = null;
        }
        OnVisualChanged();
    }

    protected virtual void OnVisualChanged() { }

    public virtual void Activate() { Activated?.Invoke(); }
    public virtual bool HandleDirection(PadAction action) => false;
    public virtual bool HandleBack() => false;
}

internal enum ButtonTone { Ghost, Primary, Success, Danger, Subtle, BlueGhost }

/// <summary>通用按钮：可选图标 + 文案，5 种色调，随状态切换。</summary>
internal sealed class FlatButton : FocusableBorder
{
    private readonly StackPanel _panel = new()
    {
        Orientation = Orientation.Horizontal,
        VerticalAlignment = VerticalAlignment.Center,
        HorizontalAlignment = HorizontalAlignment.Center
    };
    private readonly TextBlock _label = new()
    {
        FontWeight = FontWeights.SemiBold,
        VerticalAlignment = VerticalAlignment.Center
    };
    private readonly Border _iconHost = new() { VerticalAlignment = VerticalAlignment.Center };
    private ButtonTone _tone;
    private string _iconName;

    public FlatButton(string text, string? icon = null, ButtonTone tone = ButtonTone.Ghost, double height = 44, double fontSize = 14)
    {
        _tone = tone;
        _iconName = icon ?? "";
        _label.Text = text;
        _label.FontSize = fontSize;
        Height = height;
        Padding = new Thickness(16, 0, 16, 0);
        Cursor = Cursors.Hand;
        Child = _panel;

        if (_iconName.Length > 0)
        {
            _iconHost.Margin = new Thickness(0, 0, 8, 0);
            _panel.Children.Add(_iconHost);
        }
        _panel.Children.Add(_label);

        InitFrame(Theme.Card2, Theme.BorderLight, 1.5, 12);
        ApplyTone();
        MouseEnter += (_, __) => { if (!IsFocusedVisual) Background = HoverBg(); };
        MouseLeave += (_, __) => { if (!IsFocusedVisual) Background = NormalBgBrush; };
        MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            Activate();
        };
    }

    public void SetText(string text) => _label.Text = text;

    public void SetText(string text, string? icon)
    {
        _label.Text = text;
        string n = icon ?? "";
        if (n == _iconName) return;
        _iconName = n;
        _panel.Children.Clear();
        if (_iconName.Length > 0)
        {
            _iconHost.Margin = new Thickness(0, 0, 8, 0);
            _panel.Children.Add(_iconHost);
        }
        _panel.Children.Add(_label);
        ApplyTone();
    }

    public void SetTone(ButtonTone tone)
    {
        if (_tone == tone) return;
        _tone = tone;
        ApplyTone();
    }

    public void SetSlim(double height, double fontSize, Thickness padding)
    {
        Height = height;
        _label.FontSize = fontSize;
        Padding = padding;
    }

    private Brush HoverBg()
    {
        switch (_tone)
        {
            case ButtonTone.Primary: return Theme.B("#3F80F5");
            case ButtonTone.Success: return Theme.B("#27A873");
            case ButtonTone.Danger: return Theme.B("#3A2228");
            case ButtonTone.Subtle: return Theme.B("#18202D");
            case ButtonTone.BlueGhost: return Theme.B("#1C3157");
            default: return Theme.CardHover;
        }
    }

    private void ApplyTone()
    {
        Brush bg, border, fg, focusBg;
        switch (_tone)
        {
            case ButtonTone.Primary:
                bg = Theme.B("#2E6BE0"); border = Theme.B("#2E6BE0"); fg = Brushes.White; focusBg = Theme.B("#3F80F5");
                break;
            case ButtonTone.Success:
                bg = Theme.B("#1E8E5F"); border = Theme.B("#1E8E5F"); fg = Brushes.White; focusBg = Theme.B("#27A873");
                break;
            case ButtonTone.Danger:
                bg = Theme.B("#2A1A1E"); border = Theme.B("#5A2E35"); fg = Theme.B("#FF9C9C"); focusBg = Theme.B("#382027");
                break;
            case ButtonTone.Subtle:
                bg = Brushes.Transparent; border = Brushes.Transparent; fg = Theme.Text2; focusBg = Theme.B("#18202D");
                break;
            case ButtonTone.BlueGhost:
                bg = Theme.BlueBg; border = Theme.B("#2B4676"); fg = Theme.B("#8FBBFF"); focusBg = Theme.B("#1C3157");
                break;
            default:
                bg = Theme.Card2; border = Theme.BorderLight; fg = Theme.Text; focusBg = Theme.CardHover;
                break;
        }
        NormalBgBrush = bg;
        NormalBorderBrush = border;
        FocusBgBrush = focusBg;
        _label.Foreground = fg;
        if (_iconName.Length > 0)
            _iconHost.Child = Icons.Get(_iconName, fg, 18);
        if (IsFocusedVisual)
        {
            BorderBrush = Theme.FocusBorder;
            Background = focusBg;
            Effect = Theme.FocusGlow();
        }
        else
        {
            Background = bg;
            BorderBrush = border;
            Effect = null;
        }
    }
}

/// <summary>标题栏图标按钮（鼠标用，不进入手柄焦点链）。</summary>
internal sealed class IconButton : Border
{
    private readonly Border _host = new() { Width = 18, Height = 18, VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center };
    private string _iconName;
    private readonly bool _dangerHover;
    private readonly Action _onClick;
    private static readonly Brush HoverBg = Theme.B("#1B2432");
    private static readonly Brush DangerBg = Theme.B("#E04343");

    public IconButton(string icon, string tip, Action onClick, bool dangerHover = false)
    {
        _iconName = icon;
        _dangerHover = dangerHover;
        _onClick = onClick;
        Width = 42;
        Height = 34;
        CornerRadius = new CornerRadius(8);
        Background = Brushes.Transparent;
        Cursor = Cursors.Hand;
        Child = _host;
        _host.Child = Icons.Get(_iconName, Theme.Text2, 14);
        MouseEnter += (_, __) => SetHover(true);
        MouseLeave += (_, __) => SetHover(false);
        MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            try { _onClick(); } catch { }
        };
    }

    public void SetIcon(string icon)
    {
        _iconName = icon;
        _host.Child = Icons.Get(_iconName, Theme.Text2, 14);
    }

    private void SetHover(bool hover)
    {
        if (hover)
        {
            Background = _dangerHover ? DangerBg : HoverBg;
            _host.Child = Icons.Get(_iconName, _dangerHover ? Brushes.White : Theme.Text, 14);
        }
        else
        {
            Background = Brushes.Transparent;
            _host.Child = Icons.Get(_iconName, Theme.Text2, 14);
        }
    }
}

/// <summary>侧边栏导航按钮（鼠标 / LB RB 切换页面用，不参与页面内的几何焦点）。</summary>
internal sealed class NavButton : Border
{
    private readonly Border _indicator = new()
    {
        Width = 3.5,
        Height = 22,
        CornerRadius = new CornerRadius(2),
        Background = Theme.Blue,
        VerticalAlignment = VerticalAlignment.Center,
        Visibility = Visibility.Collapsed
    };
    private readonly Border _iconHost = new() { Width = 22, Height = 22, VerticalAlignment = VerticalAlignment.Center };
    private readonly TextBlock _label;
    private readonly string _iconName;
    private bool _selected;

    public Action? Clicked { get; set; }

    public NavButton(string icon, string label)
    {
        _iconName = icon;
        _label = Theme.T(label, 14.5, Theme.Text2, semiBold: true);
        Height = 50;
        CornerRadius = new CornerRadius(12);
        Background = Brushes.Transparent;
        Cursor = Cursors.Hand;
        Margin = new Thickness(0, 0, 0, 4);

        var grid = new Grid();
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(3.5) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(14) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(12) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.Children.Add(_indicator);
        Grid.SetColumn(_indicator, 0);
        grid.Children.Add(_iconHost);
        Grid.SetColumn(_iconHost, 2);
        grid.Children.Add(_label);
        Grid.SetColumn(_label, 4);
        Child = grid;

        MouseEnter += (_, __) => { if (!_selected) Background = Theme.B("#141B27"); };
        MouseLeave += (_, __) => { if (!_selected) Background = Brushes.Transparent; };
        MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            Clicked?.Invoke();
        };
        ApplyVisual();
    }

    public void SetSelected(bool selected)
    {
        _selected = selected;
        ApplyVisual();
    }

    private void ApplyVisual()
    {
        if (_selected)
        {
            Background = Theme.BlueBg;
            _indicator.Visibility = Visibility.Visible;
            _label.Foreground = Theme.Text;
            _iconHost.Child = Icons.Get(_iconName, Theme.B("#7FB0FF"), 20);
        }
        else
        {
            Background = Brushes.Transparent;
            _indicator.Visibility = Visibility.Collapsed;
            _label.Foreground = Theme.Text2;
            _iconHost.Child = Icons.Get(_iconName, Theme.Text2, 20);
        }
    }
}

/// <summary>帧率预设方块（30 / 40 / 45 / 60 / 90 / 120）。</summary>
internal sealed class TileButton : FocusableBorder
{
    public int Fps { get; }
    private readonly TextBlock _num;
    private bool _selected;
    private static readonly Brush SelectedBg = Theme.B("#1C3157");
    private static readonly Brush SelectedBorder = Theme.Blue;
    private static readonly Brush FocusBg = Theme.B("#22385C");

    public TileButton(int fps, Action onSelected)
    {
        Fps = fps;
        _num = new TextBlock
        {
            Text = fps.ToString(),
            FontSize = 23,
            FontWeight = FontWeights.Bold,
            Foreground = Theme.Text,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center
        };
        var unit = new TextBlock
        {
            Text = "FPS",
            FontSize = 10.5,
            Foreground = Theme.Text2,
            Margin = new Thickness(4, 0, 0, 3),
            VerticalAlignment = VerticalAlignment.Bottom
        };
        var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
        row.Children.Add(_num);
        row.Children.Add(unit);

        MinHeight = 54;
        Padding = new Thickness(4);
        Cursor = Cursors.Hand;
        Child = row;
        InitFrame(Theme.Card2, Theme.BorderLight, 1.5, 12);
        FocusBgBrush = FocusBg;
        MouseLeftButtonUp += (_, e) => { e.Handled = true; onSelected(); };
    }

    public void SetSelected(bool selected)
    {
        _selected = selected;
        NormalBgBrush = _selected ? SelectedBg : Theme.Card2;
        NormalBorderBrush = _selected ? SelectedBorder : Theme.BorderLight;
        _num.Foreground = _selected ? Brushes.White : Theme.Text;
        ApplyVisual();
    }

    protected override void ApplyVisual()
    {
        if (IsFocusedVisual)
        {
            BorderBrush = Theme.FocusBorder;
            Background = FocusBg;
            Effect = Theme.FocusGlow();
            return;
        }
        Effect = null;
        BorderBrush = _selected ? SelectedBorder : Theme.BorderLight;
        Background = _selected ? SelectedBg : Theme.Card2;
    }
}

/// <summary>分段选择器里的一项。</summary>
internal sealed class SegmentButton : FocusableBorder
{
    private readonly TextBlock _label;
    private bool _selected;
    public Action? Selected { get; set; }

    public SegmentButton(string text, string sub = "")
    {
        _label = new TextBlock
        {
            Text = text,
            FontSize = 13.5,
            FontWeight = FontWeights.SemiBold,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
            Foreground = Theme.Text2
        };
        var panel = new StackPanel { VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center };
        panel.Children.Add(_label);
        if (sub.Length > 0)
        {
            var s = new TextBlock
            {
                Text = sub,
                FontSize = 10.5,
                Foreground = Theme.Text3,
                HorizontalAlignment = HorizontalAlignment.Center,
                Margin = new Thickness(0, 1, 0, 0)
            };
            panel.Children.Add(s);
        }
        Height = 48;
        Cursor = Cursors.Hand;
        Child = panel;
        InitFrame(Brushes.Transparent, Brushes.Transparent, 1.5, 9);
        FocusBgBrush = Theme.B("#1D2F4F");
        MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            Selected?.Invoke();
        };
    }

    public void SetSelected(bool selected)
    {
        _selected = selected;
        NormalBgBrush = selected ? Theme.B("#243F6E") : Brushes.Transparent;
        NormalBorderBrush = Brushes.Transparent;
        _label.Foreground = selected ? Brushes.White : Theme.Text2;
        ApplyVisual();
    }

    protected override void ApplyVisual()
    {
        if (IsFocusedVisual)
        {
            BorderBrush = Theme.FocusBorder;
            Background = Theme.B("#1D2F4F");
            Effect = Theme.FocusGlow();
            return;
        }
        Effect = null;
        BorderBrush = Brushes.Transparent;
        Background = _selected ? Theme.B("#243F6E") : Brushes.Transparent;
    }
}

/// <summary>两段（或多段）分段选择器：外层圆角槽 + 内部 SegmentButton。</summary>
internal sealed class SegmentedControl : Border
{
    private readonly List<SegmentButton> _buttons = new();
    private readonly Grid _grid = new();
    private int _selectedIndex;

    public event Action<int>? SelectionChanged;
    public IReadOnlyList<SegmentButton> Buttons => _buttons;

    public SegmentedControl()
    {
        Background = Theme.B("#10151E");
        BorderBrush = Theme.Border;
        BorderThickness = new Thickness(1.5);
        CornerRadius = new CornerRadius(13);
        Padding = new Thickness(4);
        Child = _grid;
    }

    public void AddOption(string text, string sub = "")
    {
        var btn = new SegmentButton(text, sub);
        int index = _buttons.Count;
        btn.Selected = () => Select(index, true);
        _buttons.Add(btn);
        _grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        Grid.SetColumn(btn, index);
        _grid.Children.Add(btn);
        btn.SetSelected(index == _selectedIndex);
    }

    public int SelectedIndex => _selectedIndex;

    public void Select(int index, bool raise)
    {
        if (index < 0 || index >= _buttons.Count) return;
        bool changed = _selectedIndex != index;
        _selectedIndex = index;
        for (int i = 0; i < _buttons.Count; i++) _buttons[i].SetSelected(i == index);
        if (raise && changed) SelectionChanged?.Invoke(index);
    }
}

/// <summary>开关行：左侧标题 + 说明，右侧滑动开关。</summary>
internal sealed class ToggleSwitch : FocusableBorder
{
    private readonly Border _track = new()
    {
        Width = 46,
        Height = 26,
        CornerRadius = new CornerRadius(13),
        VerticalAlignment = VerticalAlignment.Center,
        HorizontalAlignment = HorizontalAlignment.Right
    };
    private readonly Border _knob = new()
    {
        Width = 20,
        Height = 20,
        CornerRadius = new CornerRadius(10),
        Background = Brushes.White,
        VerticalAlignment = VerticalAlignment.Center
    };
    private readonly TextBlock _label;
    private readonly TextBlock _sub;
    private bool _on;

    public event Action<bool>? Toggled;
    public bool IsOn => _on;

    public ToggleSwitch(string label, string sub)
    {
        _label = Theme.T(label, 14.5, Theme.Text, semiBold: true);
        _sub = Theme.T(sub, 12, Theme.Text2);
        _sub.TextWrapping = TextWrapping.Wrap;
        _sub.Margin = new Thickness(0, 2, 0, 0);
        var left = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 16, 0) };
        left.Children.Add(_label);
        left.Children.Add(_sub);

        _track.Child = _knob;
        var grid = new Grid();
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.Children.Add(left);
        Grid.SetColumn(_track, 1);
        grid.Children.Add(_track);

        MinHeight = 62;
        Padding = new Thickness(16, 10, 14, 10);
        Cursor = Cursors.Hand;
        Child = grid;
        InitFrame(Theme.Card, Theme.Border, 1.5, 13);
        MouseLeftButtonUp += (_, e) => { e.Handled = true; Activate(); };
        Refresh();
    }

    public void SetOn(bool on, bool raise = false)
    {
        bool changed = _on != on;
        _on = on;
        Refresh();
        if (raise && changed) Toggled?.Invoke(_on);
    }

    public override void Activate()
    {
        _on = !_on;
        Refresh();
        Toggled?.Invoke(_on);
        base.Activate();
    }

    private void Refresh()
    {
        _track.Background = _on ? Theme.Green : Theme.B("#2A3446");
        _knob.Margin = new Thickness(_on ? 23 : 3, 0, 0, 0);
    }
}

/// <summary>总览页的工具入口卡片。</summary>
internal sealed class EntryCardButton : FocusableBorder
{
    private readonly Border _iconTile = new()
    {
        Width = 48,
        Height = 48,
        CornerRadius = new CornerRadius(13),
        VerticalAlignment = VerticalAlignment.Center,
        HorizontalAlignment = HorizontalAlignment.Left
    };
    private readonly TextBlock _title;
    private readonly TextBlock _desc;
    private readonly string _iconName;
    private readonly Brush _tint;
    private readonly Brush _tintBg;

    public EntryCardButton(string icon, Brush tint, Brush tintBg, string title, string desc, double height = 92)
    {
        _iconName = icon;
        _tint = tint;
        _tintBg = tintBg;
        _iconTile.Background = tintBg;
        _iconTile.Child = Icons.Get(icon, tint, 24);

        _title = Theme.T(title, 15.5, Theme.Text, semiBold: true);
        _desc = Theme.T(desc, 12, Theme.Text2);
        _desc.Margin = new Thickness(0, 3, 0, 0);
        var texts = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(14, 0, 8, 0) };
        texts.Children.Add(_title);
        texts.Children.Add(_desc);

        var chev = new Border { Child = Icons.Get("chevronRight", Theme.Text3, 18), VerticalAlignment = VerticalAlignment.Center };

        var grid = new Grid();
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.Children.Add(_iconTile);
        Grid.SetColumn(texts, 1);
        grid.Children.Add(texts);
        Grid.SetColumn(chev, 2);
        grid.Children.Add(chev);

        Height = height;
        Padding = new Thickness(16, 0, 14, 0);
        Cursor = Cursors.Hand;
        Child = grid;
        InitFrame(Theme.Card, Theme.Border, 1.5, 15);
        FocusBgBrush = Theme.CardHover;
        MouseLeftButtonUp += (_, e) => { e.Handled = true; Activate(); };
    }
}

/// <summary>游戏冰箱进程列表的一行。</summary>
internal sealed class ProcessRow : FocusableBorder, IFocusKeyed
{
    public string FocusKey => "row:" + Entry.Pid;

    private readonly Border _iconBox = new()
    {
        Width = 34,
        Height = 34,
        CornerRadius = new CornerRadius(9),
        Background = Theme.B("#1B2433"),
        VerticalAlignment = VerticalAlignment.Center
    };
    private readonly TextBlock _title = new()
    {
        FontSize = 13.5,
        FontWeight = FontWeights.SemiBold,
        Foreground = Theme.Text,
        TextTrimming = TextTrimming.CharacterEllipsis,
        VerticalAlignment = VerticalAlignment.Center
    };
    private readonly TextBlock _sub = Theme.T("", 11.5, Theme.Text2);
    private readonly Border _chip = new()
    {
        CornerRadius = new CornerRadius(999),
        Padding = new Thickness(9, 3, 9, 3),
        VerticalAlignment = VerticalAlignment.Center,
        Visibility = Visibility.Collapsed
    };
    private readonly TextBlock _chipText = new() { FontSize = 11, FontWeight = FontWeights.SemiBold };
    private bool _isTarget;

    public WindowEntry Entry { get; }
    public int Pid => Entry.Pid;
    public string TitleText => Entry.Title;

    public ProcessRow(WindowEntry entry, BitmapSource? icon, string chipText, Brush chipBg, Brush chipFg, bool isTarget)
    {
        Entry = entry;
        _isTarget = isTarget;
        if (icon != null)
        {
            _iconBox.Background = Brushes.Transparent;
            var img = new Image
            {
                Source = icon,
                Width = 32,
                Height = 32,
                Stretch = Stretch.Uniform,
                VerticalAlignment = VerticalAlignment.Center,
                HorizontalAlignment = HorizontalAlignment.Center
            };
            RenderOptions.SetBitmapScalingMode(img, BitmapScalingMode.HighQuality);
            _iconBox.Child = img;
        }
        else
        {
            _iconBox.Child = Icons.Get("gamepad", Theme.Text2, 18);
        }

        _title.Text = string.IsNullOrWhiteSpace(entry.Title) ? entry.Name : entry.Title;
        long wsMb = entry.Ws / (1024L * 1024L);
        _sub.Text = entry.Name + "  ·  PID " + entry.Pid + "  ·  " + wsMb + " MB";

        if (chipText.Length > 0)
        {
            _chip.Background = chipBg;
            _chipText.Text = chipText;
            _chipText.Foreground = chipFg;
            _chip.Child = _chipText;
            _chip.Visibility = Visibility.Visible;
        }

        var texts = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(11, 0, 8, 0) };
        texts.Children.Add(_title);
        texts.Children.Add(_sub);

        var grid = new Grid();
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.Children.Add(_iconBox);
        Grid.SetColumn(texts, 1);
        grid.Children.Add(texts);
        Grid.SetColumn(_chip, 2);
        grid.Children.Add(_chip);

        Height = 54;
        Padding = new Thickness(9, 0, 11, 0);
        Margin = new Thickness(0, 0, 0, 5);
        Cursor = Cursors.Hand;
        Child = grid;
        Brush normalBg = isTarget ? Theme.BlueBg : Brushes.Transparent;
        Brush normalBorder = isTarget ? Theme.B("#2E4C7D") : Brushes.Transparent;
        InitFrame(normalBg, normalBorder, 1.5, 11);
        FocusBgBrush = isTarget ? Theme.B("#1B3052") : Theme.CardHover;
        MouseLeftButtonUp += (_, e) => { e.Handled = true; Activate(); };
    }

    protected override void ApplyVisual()
    {
        if (IsFocusedVisual)
        {
            BorderBrush = Theme.FocusBorder;
            Background = FocusBgBrush;
            Effect = Theme.FocusGlow();
            return;
        }
        Effect = null;
        BorderBrush = _isTarget ? Theme.B("#2E4C7D") : Brushes.Transparent;
        Background = _isTarget ? Theme.BlueBg : Brushes.Transparent;
    }
}

/// <summary>搜索框：作为手柄焦点链的一环，聚焦后可直接用键盘输入。</summary>
internal sealed class SearchBox : FocusableBorder
{
    private readonly TextBox _text = new()
    {
        Background = Brushes.Transparent,
        BorderThickness = new Thickness(0),
        Foreground = Theme.Text,
        CaretBrush = Theme.Text,
        SelectionBrush = Theme.Blue,
        FontSize = 14,
        VerticalContentAlignment = VerticalAlignment.Center,
        Margin = new Thickness(30, 0, 8, 0),
        Padding = new Thickness(0)
    };
    private readonly TextBlock _placeholder = new()
    {
        Text = "搜索游戏名 / 窗口标题 / PID",
        FontSize = 13.5,
        Foreground = Theme.Text3,
        VerticalAlignment = VerticalAlignment.Center,
        Margin = new Thickness(34, 0, 0, 0),
        IsHitTestVisible = false
    };

    public event Action<string>? TextChanged2;
    public event Action? Submitted;
    public Action<SearchBox>? RequestFocus;

    public string Text => _text.Text;

    public SearchBox()
    {
        Height = 44;
        Child = new Grid();
        var g = (Grid)Child;
        g.Children.Add(_placeholder);
        g.Children.Add(_text);
        var icon = new Border
        {
            Child = Icons.Get("search", Theme.Text3, 15),
            VerticalAlignment = VerticalAlignment.Center,
            HorizontalAlignment = HorizontalAlignment.Left,
            Margin = new Thickness(12, 0, 0, 0),
            IsHitTestVisible = false
        };
        g.Children.Add(icon);
        InitFrame(Theme.B("#0F141D"), Theme.Border, 1.5, 12);
        FocusBgBrush = Theme.B("#141D2C");

        _text.TextChanged += (_, __) =>
        {
            _placeholder.Visibility = _text.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
            TextChanged2?.Invoke(_text.Text);
        };
        _text.PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.Enter)
            {
                e.Handled = true;
                Submitted?.Invoke();
            }
            else if (e.Key == Key.Escape)
            {
                e.Handled = true;
                if (_text.Text.Length > 0) Clear();
                else Submitted?.Invoke();
            }
            else if (e.Key == Key.Tab)
            {
                // Tab 不参与 WPF 键盘焦点导航，避免焦点跑到搜索框之外
                e.Handled = true;
            }
        };
        MouseLeftButtonDown += (_, e) =>
        {
            RequestFocus?.Invoke(this);
            _text.Focus();
            e.Handled = true;
        };
        _text.PreviewMouseLeftButtonDown += (_, __) =>
        {
            RequestFocus?.Invoke(this);
        };
    }

    public void Clear()
    {
        _text.Text = "";
    }

    public override void SetFocused(bool focused)
    {
        base.SetFocused(focused);
        if (focused)
        {
            _text.Focus();
            _text.CaretIndex = _text.Text.Length;
        }
        else if (_text.IsKeyboardFocused || _text.IsFocused)
        {
            Keyboard.ClearFocus();
        }
    }

    public override bool HandleDirection(PadAction action)
    {
        if (action == PadAction.Left)
        {
            if (_text.CaretIndex > 0) _text.CaretIndex--;
            return true;
        }
        if (action == PadAction.Right)
        {
            if (_text.CaretIndex < _text.Text.Length) _text.CaretIndex++;
            return true;
        }
        return false;
    }

    public override bool HandleBack()
    {
        if (_text.Text.Length > 0)
        {
            Clear();
            return true;
        }
        return false;
    }
}

/// <summary>设置页的热键录制行。</summary>
internal sealed class HotkeyRow : FocusableBorder
{
    private readonly Border _chip = new()
    {
        CornerRadius = new CornerRadius(9),
        Background = Theme.B("#10151E"),
        BorderBrush = Theme.Border,
        BorderThickness = new Thickness(1.5),
        Padding = new Thickness(14, 7, 14, 7),
        VerticalAlignment = VerticalAlignment.Center
    };
    private readonly TextBlock _chipText = new()
    {
        FontSize = 14,
        FontWeight = FontWeights.SemiBold,
        Foreground = Theme.Text,
        FontFamily = new FontFamily("Consolas, Segoe UI")
    };
    private readonly TextBlock _sub;
    private readonly string _baseSubText;
    private readonly string _caption;
    private bool _recording;

    public event Action? RecordRequested;
    public bool IsRecording => _recording;

    public HotkeyRow(string iconName, string caption, string sub, string combo)
    {
        _caption = caption;
        _baseSubText = sub;
        _sub = Theme.T(sub, 12, Theme.Text2);
        _sub.Margin = new Thickness(0, 2, 0, 0);
        var title = Theme.T(caption, 14.5, Theme.Text, semiBold: true);
        var texts = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        texts.Children.Add(title);
        texts.Children.Add(_sub);

        var iconBox = new Border
        {
            Width = 38,
            Height = 38,
            CornerRadius = new CornerRadius(10),
            Background = Theme.B("#1B2433"),
            VerticalAlignment = VerticalAlignment.Center,
            Child = Icons.Get(iconName, Theme.Text2, 19)
        };
        _chip.Child = _chipText;
        _chipText.Text = combo;

        var grid = new Grid();
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.Children.Add(iconBox);
        Grid.SetColumn(texts, 1);
        texts.Margin = new Thickness(12, 0, 10, 0);
        grid.Children.Add(texts);
        Grid.SetColumn(_chip, 2);
        grid.Children.Add(_chip);

        Height = 64;
        Padding = new Thickness(14, 0, 14, 0);
        Cursor = Cursors.Hand;
        Child = grid;
        InitFrame(Theme.Card, Theme.Border, 1.5, 13);
        MouseLeftButtonUp += (_, e) => { e.Handled = true; Activate(); };
    }

    public override void Activate()
    {
        RecordRequested?.Invoke();
        base.Activate();
    }

    public void SetCombo(string combo)
    {
        _recording = false;
        _chipText.Text = combo;
        _chipText.Foreground = Theme.Text;
        _chip.BorderBrush = Theme.Border;
        _sub.Text = _baseSubText;
    }

    public void SetRecording()
    {
        _recording = true;
        _chipText.Text = "请按下新按键…";
        _chipText.Foreground = Theme.Amber;
        _chip.BorderBrush = Theme.Amber;
        _sub.Text = "按 Esc 取消（F1–F12 可直接设置，其余按键需搭配 Ctrl / Alt / Shift）";
    }
}